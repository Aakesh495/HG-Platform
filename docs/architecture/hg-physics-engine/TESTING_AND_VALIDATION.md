# Testing and Validation

## Automated Test Suite (`hg-physics`)

| Suite | File | Count | Coverage |
|---|---|---|---|
| Unit tests | `engines/hg-physics/src/world.rs` | 1 | `body_slot_retires_permanently_at_max_generation` (`u32::MAX` non-wrapping retirement) |
| Integration tests | `engines/hg-physics/tests/physics_engine_tests.rs` | 7 | Rigid-body types/forces/torques/impulses/damping/NaN validation; sleeping & waking; narrow-phase pairwise coverage (`Sphere`/`Aabb`/`Obb`/`Capsule`/`Plane`) & non-overlap; restitution, Coulomb friction, sensors, and energy stability; `Distance` constraint, raycast/overlap/closest-point queries, filtering, and cascade removal; lifecycle, max-substep clamp, determinism, and world isolation; `hg_core::Engine` mounting + `MemoryBudgetManager` + `hg_performance` gauges + `PhysicsWorldHook` + `hg_entity::PhysicsBridge` live sync |
| Doc tests | `hg-physics` | 0 | Clean compilation |

**Total `hg-physics` tests:** 8 passed; 0 failed; 0 ignored.

## Full Workspace Validation (Single Run)

Executed on `phase-5/hg-physics-engine` (Windows 11, `x86_64-pc-windows-gnu`, `rustc 1.100.1`):

| Check | Command | Result |
|---|---|---|
| Formatting | `cargo fmt --all -- --check` | PASS (exit 0) |
| Workspace check | `cargo check --workspace --all-targets` | PASS (exit 0; pre-existing local GNU `winres` warning only) |
| Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | PASS (exit 0; zero warnings in `hg-physics`) |
| Workspace tests | `cargo test --workspace --no-fail-fast` | PASS — **211 passed; 0 failed; 10 ignored** across 45 suites (single run; no overlapping package runs added) |
| Documentation | `cargo doc -p hg-core -p hg-entity -p hg-physics --no-deps` | PASS (exit 0; 0 warnings) |
| Release build | `cargo build --workspace --release` | PASS (exit 0; pre-existing local GNU `winres` warning only) |

## Safety, Licensing & Boundary Verification

- **`unsafe` audit (`engines/hg-physics/src/*.rs`):** `#![forbid(unsafe_code)]` enforced at crate root; `Select-String '\bunsafe\b'` matched only a doc comment.
- **License provenance:** `hg-physics` declares `license = "LGPL-3.0-or-later"`.
- **MIT/LGPL boundary:**
  - `cargo tree -p hg-launcher -e normal | Select-String 'hg-core|hg-entity|hg-physics|hg-performance|hg-simd|hg-chunk-store'` → **0 matches**
  - `cargo tree -p hg-native-client -e normal | Select-String 'hg-core|hg-entity|hg-physics|hg-performance|hg-simd|hg-chunk-store'` → **0 matches**
- **Dependency changes:** Only the new internal workspace member `hg-physics` was added to `Cargo.toml` and `Cargo.lock`. Zero external crates were added or upgraded.

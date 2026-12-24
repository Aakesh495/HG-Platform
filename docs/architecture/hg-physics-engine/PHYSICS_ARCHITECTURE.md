# HG Physics Engine — Architecture

## Overview

`hg-physics` (`engines/hg-physics`) is the **HG Physics Engine**, an `LGPL-3.0-or-later`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]` Rust crate implementing safe, deterministic rigid-body dynamics, collision detection/response, basic constraints, spatial queries, and `hg-core` subsystem integration.

## Crate Boundaries

```text
hg-performance (LGPL-3.0-or-later)
        ▲
        │
hg-core (LGPL-3.0-or-later)
        ▲
        │
hg-physics (LGPL-3.0-or-later)  ◄── Trait port: PhysicsWorldHook (future hg-world)
        ▲
        │ (dev-dependency integration test only)
hg-entity (LGPL-3.0-or-later)   ◄── PhysicsBridge adapter tested end-to-end
```

- **Dependencies:** `hg-core`, `hg-performance`, `serde` (workspace), `thiserror` (workspace).
- **Dev-dependencies:** `hg-entity`, `serde_json` (workspace).
- **Zero new third-party crates** were added (`Vec3`, `Quat`, `Mat3`, and `PhysicsTransform` are self-contained `f64` primitives).
- **MIT/LGPL boundary:** `apps/hg-launcher`, `crates/*`, and `runtimes/hg-native-client` have zero dependencies on `hg-physics` or any LGPL crate.

## Module Consolidation

Rather than splitting into six small crates, the architecture consolidates cleanly into one crate matching `engines/hg-core` and `engines/hg-entity`:

| Module | File | Responsibility |
|---|---|---|
| `math` | `src/math.rs` | `Vec3`, `Quat`, `Mat3`, `PhysicsTransform`, finite checks |
| `error` | `src/error.rs` | `PhysicsError`, `PhysicsResult` |
| `body` | `src/body.rs` | `PhysicsWorldId`, `BodyId`, `BodyKind`, `PhysicsMaterial`, `RigidBodyDescriptor`, `RigidBody` |
| `shape` | `src/shape.rs` | `ColliderId`, `CollisionFilter`, `Aabb3`, `Shape`, `ColliderDescriptor`, `Collider` |
| `broadphase` | `src/broadphase.rs` | Deterministic X-axis `BroadPhaseSap` (infinite planes handled separately) |
| `narrowphase` | `src/narrowphase.rs` | Analytic pairwise tests + `ContactPoint` / `ContactManifold` |
| `solver` | `src/solver.rs` | `SolverConfig`, sequential impulse contact solver, Coulomb friction, positional correction |
| `constraints` | `src/constraints.rs` | `ConstraintId`, `ConstraintKind` (`Distance`, `Fixed`), sequential solver |
| `query` | `src/query.rs` | `Ray`, `QueryFilter`, `RaycastHit`, `OverlapHit`, `DistanceHit` |
| `world` | `src/world.rs` | `PhysicsConfig`, `PhysicsWorld`, lifecycle, fixed step, cascade removal |
| `diagnostics` | `src/diagnostics.rs` | `PhysicsWorldState`, `PhysicsDiagnosticsSnapshot` |
| `integration` | `src/integration.rs` | `PhysicsEngineSubsystem`, `PhysicsWorldHook`, `hg-performance` gauges |

## Coordinate & Unit Conventions

- Right-handed, Y-up (`+X` right, `+Y` up, `+Z` forward).
- SI units: meters (`m`), kilograms (`kg`), seconds (`s`), radians (`rad`).
- Default gravity: `(0.0, -9.81, 0.0) m/s²`.
- Quaternions stored `(x, y, z, w)`, normalized on validation and after angular integration.

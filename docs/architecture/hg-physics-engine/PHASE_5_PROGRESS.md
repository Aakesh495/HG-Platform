# Phase 5 — HG Physics Engine: Progress Log

- **Branch:** `phase-5/hg-physics-engine` (branched from `phase-6/hg-entity-engine` commit `2aca22309f6cdc13a3b473a32a259992041078ba`)
- **Docs Path:** `docs/architecture/hg-physics-engine/` (non-colliding path preserving launcher-track `docs/architecture/phase-5/`)
- **Prerequisites Note:** `hg-graphics` and `hg-world` do not yet exist in the repository; integration is delivered through `hg-core::Subsystem`, `hg-performance::Registry`, trait port `PhysicsWorldHook`, and dev-dependency verification against `hg_entity::PhysicsBridge`.

## Subphase Status

| Subphase | Scope | Status | Evidence |
|---|---|---|---|
| **5.0** | Architecture & design | Complete | Single cohesive crate `engines/hg-physics` (`LGPL-3.0-or-later`, `#![forbid(unsafe_code)]`, zero new external dependencies). See [`PHYSICS_ARCHITECTURE.md`](PHYSICS_ARCHITECTURE.md). |
| **5.1** | Physics Core | Complete | `world.rs`, `error.rs`, `diagnostics.rs` — lifecycle (`Created`/`Initialized`/`Running`/`Paused`/`ShutDown`), `PhysicsConfig`, generational `BodyId`/`ColliderId`/`ConstraintId` with `u32::MAX` non-wrapping retirement. |
| **5.2** | Rigid Body System | Complete | `body.rs`, `math.rs` — `Static`/`Dynamic`/`Kinematic`, forces, torques, force-at-point, impulses, gravity scale, damping, sleeping/waking, finite checks. |
| **5.3** | Collision Detection | Complete | `shape.rs`, `broadphase.rs`, `narrowphase.rs` — `Sphere`/`Aabb`/`Obb`/`Capsule`/`Plane`, SAP broad phase, analytic narrow phase, layers/masks, sensors. |
| **5.4** | Collision Response | Complete | `solver.rs` — sequential impulses, restitution velocity threshold, Coulomb friction, angular impulses, slop-based positional correction, NaN safeguard. |
| **5.5** | Queries & Constraints | Complete | `query.rs`, `constraints.rs` — raycast, shape overlap, closest point, `Distance` & `Fixed` constraints. |
| **5.6** | HG Core & World/Entity Integration | Complete (ports + `hg-entity` bridge test) | `integration.rs` — `PhysicsEngineSubsystem`, `PhysicsWorldHook`, `MemoryBudgetManager` reserve/release, `hg_performance` gauges, `hg_entity::PhysicsBridge` integration test. |
| **5.7** | Performance & Optimization | Complete | `examples/physics_bench.rs` measured on Ryzen 7 5825U (`0.576 ms/step` for 1,000 dynamic spheres + ground plane). |
| **5.8** | Docs, validation, commit & CI | Docs & local validation complete (CI runs after push) | Full docs in `docs/architecture/hg-physics-engine/`, workspace validation (211 passed, 0 failed, 10 ignored), MIT/LGPL boundary (0 matches), ready to commit & push to `origin/phase-5/hg-physics-engine`. |

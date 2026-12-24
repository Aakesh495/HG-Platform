# Timestep and Numerical Stability

## Fixed-Timestep Accumulator

`PhysicsWorld::step(frame_dt_secs)` decouples simulation from rendering frame rate:
- Rejects negative and non-finite `frame_dt_secs`.
- Clamps accumulated time to `fixed_dt_secs * max_substeps` (default `1/60 s * 5 = 83.3 ms`) to prevent spiral-of-death stalls.
- Executes at most `max_substeps` deterministic calls to `step_fixed(fixed_dt_secs)`.
- `pause()` and `resume()` zero the accumulator so resuming never causes a catch-up burst.
- When mounted inside `hg_core::Engine`, `PhysicsEngineSubsystem::fixed_update` executes `step_fixed(dt.as_secs_f64())` directly under `hg-core`'s integer-nanosecond `EngineLoop` without duplicating accumulator logic.

## Numerical Safeguards

- **Double precision (`f64`):** Avoids single-precision jitter at large world coordinates and matches `hg_entity::EntityTransform` directly.
- **Boundary validation:** `validate_finite` / `Vec3::validate` / `Quat::validate_normalized` reject NaN/Inf and degenerate normals/axes on every public entry point.
- **Integration safety:** After semi-implicit Euler integration, if any dynamic body state becomes non-finite, velocities are zeroed and position update is skipped rather than propagating NaN.
- **Rotation normalization:** Quaternions are re-normalized after every integration step, falling back to `Quat::IDENTITY` if degenerate.
- **Damping stability:** `1.0 / (1.0 + damping * dt)` remains strictly in `(0, 1]` for all `damping >= 0, dt >= 0`.

## Determinism Scope

- Broad-phase SAP sorts deterministically by `(min.x, collider_idx)`.
- Slot iteration order is deterministic vector index order.
- Identical worlds stepped with identical inputs produce identical positions and velocities on the same binary and target (tested in `lifecycle_accumulator_determinism_and_world_isolation`).
- **Bitwise cross-platform / cross-compiler determinism is not claimed.**

# Collision Response & Constraints

Sources:
- [`engines/hg-physics/src/solver.rs`](../../../engines/hg-physics/src/solver.rs)
- [`engines/hg-physics/src/constraints.rs`](../../../engines/hg-physics/src/constraints.rs)

## Sequential Impulse Solver

Default `SolverConfig`:
- `velocity_iterations`: `8`
- `penetration_slop`: `0.005 m`
- `correction_percent`: `0.45`
- `restitution_velocity_threshold`: `0.5 m/s`
- `max_correction_per_contact`: `0.25 m`

Each iteration solves solid (non-sensor) contacts with at least one dynamic body:
1. Computes relative velocity at the contact point including angular lever arms `r × ω`.
2. Skips separating contacts (`vel_along_normal > 0.0`).
3. Applies restitution only when `-vel_along_normal > restitution_velocity_threshold` (prevents jitter on resting bodies).
4. Clamps normal impulse `j >= 0.0` (no sticky adhesion) and checks `j.is_finite()`.
5. Applies Coulomb friction tangent impulse clamped to `[-μ * j, +μ * j]`.

After velocity iterations, slop-based positional correction resolves residual penetration exceeding `penetration_slop` scaled by `correction_percent` and capped at `max_correction_per_contact` to prevent explosions without adding kinetic energy.

## Constraints

Supported Phase 5 constraints (validated, generational `ConstraintId`):
- **`Distance { anchor_a, anchor_b, rest_length >= 0 }`:** Maintains target separation distance between local anchors with positional + velocity projection.
- **`Fixed { local_offset }`:** Locks body B relative to body A at `local_offset` in A's local frame.

Hinge and spring joints are intentionally deferred until multi-body island solving and angular-limit solvers are justified.

## Solver Limitations

- No warm-starting or multi-point contact manifolds yet; tall unsupported box stacks may drift slightly compared to full island/projected-Gauss-Seidel engines with 4-point clipping.
- Sequential constraint projection runs without Baumgarte stabilization on rotational degrees of freedom for `Fixed` constraints.

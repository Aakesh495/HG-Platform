# Rigid Body System

Source: [`engines/hg-physics/src/body.rs`](../../../engines/hg-physics/src/body.rs)

## Handles & Ownership

- `PhysicsWorldId(u64)` uniquely scopes handles to a world instance; cross-world lookups return `PhysicsError::WorldMismatch`.
- `BodyId { world_id, index: u32, generation: NonZeroU32 }` rejects removed/reused handles with `PhysicsError::StaleBody`.
- Slots reaching `u32::MAX` generation are permanently marked `retired = true` and never wrap around (verified by unit test `body_slot_retires_permanently_at_max_generation`).
- Removing a body cascades removal to all attached colliders and constraints so no orphan references remain.

## Body Categories

| `BodyKind` | Mass / Inertia | Gravity & Forces | Behavior |
|---|---|---|---|
| `Static` | Infinite (`inv_mass = 0`) | Ignored | Immovable world geometry (required for `Shape::Plane`) |
| `Dynamic` | Finite (`mass > 0`, `local_inertia > 0`) | Applied | Simulated via gravity, forces, torques, impulses, contacts, and damping |
| `Kinematic` | Infinite against dynamic (`inv_mass = 0`) | Ignored | User-driven velocity integrates position/rotation deterministically |

## Forces, Torques, Impulses & Materials

- `apply_force(force)`, `apply_torque(torque)`, `apply_force_at_point(force, world_point)` — accumulated and cleared every fixed step; non-zero calls wake sleeping dynamic bodies.
- `apply_impulse(impulse)`, `apply_angular_impulse(angular_impulse)` — immediate velocity deltas using `inv_mass` and world-space inverse inertia `R * I⁻¹ * Rᵀ`.
- `PhysicsMaterial { restitution in [0, 1], friction >= 0 }` combines via `min(restitution)` and `sqrt(friction_a * friction_b)`.
- Linear/angular damping uses unconditional-stability factor `1.0 / (1.0 + d * dt)`.

## Sleeping & Waking

- Dynamic bodies with `can_sleep == true` accumulate `sleep_timer` while `|v| <= sleep_linear_threshold` and `|ω| <= sleep_angular_threshold`.
- After `sleep_time_threshold` seconds (default `0.5 s`), `body.sleep()` sets `sleeping = true` and clears velocities/accumulators.
- Sleeping bodies wake immediately on non-zero forces/impulses, `set_body_position`, or impact from a moving body exceeding `2 * sleep_linear_threshold`.

## Validation

All creation descriptors and mutation APIs validate `is_finite()` (`PhysicsError::NonFiniteValue`) and domain invariants (`mass > EPSILON`, `local_inertia > EPSILON`, `damping >= 0`, `rotation` non-zero) before mutating state.

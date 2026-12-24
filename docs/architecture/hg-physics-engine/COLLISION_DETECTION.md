# Collision Detection

Sources:
- [`engines/hg-physics/src/shape.rs`](../../../engines/hg-physics/src/shape.rs)
- [`engines/hg-physics/src/broadphase.rs`](../../../engines/hg-physics/src/broadphase.rs)
- [`engines/hg-physics/src/narrowphase.rs`](../../../engines/hg-physics/src/narrowphase.rs)

## Supported Shapes

| Shape | Parameters | Notes |
|---|---|---|
| `Sphere` | `radius > 0` | Exact analytic tests everywhere |
| `Aabb` | `half_extents > 0` | Axis-aligned world box (rotation ignored for bounds/tests) |
| `Obb` | `half_extents > 0` | Oriented box rotating with owning body |
| `Capsule` | `half_height >= 0`, `radius > 0` | Local Y-axis cylindrical segment with hemisphere caps |
| `Plane` | unit `normal`, signed `offset` | Infinite half-space (`dot(n, p) == offset`), `Static` bodies only |

## Broad Phase (`BroadPhaseSap`)

- Deterministic X-axis **Sweep-and-Prune (SAP)** sorted by `(aabb.min.x, collider_idx)`.
- Infinite planes are separated from the finite AABB sweep list so `±inf` bounds never degrade pruning, then paired against every finite non-static entry.
- Same-body pairs and `Static`–`Static` pairs are skipped early.
- Reuses scratch buffers across steps (`estimated_bytes()` included in `PhysicsWorld::estimated_bytes()`).

## Narrow Phase & Contact Convention

- Supports all pairwise combinations of `Sphere`, `Aabb`, `Obb`, `Capsule`, and `Plane` (`Plane`–`Plane` returns `None`).
- `Obb`–`Obb` uses 15-axis Separating Axis Theorem (3 face normals A, 3 face normals B, 9 edge cross-products).
- `Capsule`–`Obb` evaluates segment endpoints and closest segment-to-box-center point in OBB local space.
- Every `ContactManifold::normal` is unit-length pointing from body **A → B**; `penetration >= 0.0`.

## Filtering & Sensors

- `CollisionFilter { membership: u32, mask: u32 }` checks `(a.membership & b.mask) != 0 && (b.membership & a.mask) != 0`.
- Colliders with `is_sensor = true` record overlapping pairs in `PhysicsWorld::sensor_overlaps()` every step without impulse resolution or positional correction.

## Known Limitations

- Single representative contact point per manifold (multi-point contact clipping for flat face-on-face box stacks is future work).
- `Capsule`–`Obb` samples 3 points along the capsule axis (adequate for moderate aspect ratios; extreme thin needles against box corners could miss mid-segment grazing hits).

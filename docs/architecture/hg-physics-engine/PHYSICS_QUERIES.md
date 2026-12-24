# Physics Queries

Source: [`engines/hg-physics/src/query.rs`](../../../engines/hg-physics/src/query.rs)

## Supported Queries

All query methods live on `PhysicsWorld`, validate world state (`ensure_not_shutdown`) and finite inputs, honor `QueryFilter { layer_mask, include_sensors, include_static }`, and record `last_query_us` in `PhysicsDiagnosticsSnapshot`.

| Method | Return | Acceleration |
|---|---|---|
| `raycast(ray, max_dist, filter)` | `PhysicsResult<Option<RaycastHit>>` | AABB slab early-out before analytic narrow-phase shape raycast |
| `overlap_shape(shape, transform, filter)` | `PhysicsResult<Vec<OverlapHit>>` | Query AABB vs collider AABB early-out before `collide_shapes` |
| `closest_point(point, filter)` | `PhysicsResult<Option<DistanceHit>>` | Analytic unsigned distance (`0.0` when inside/touching) |

## Ray Validation & Shape Support

- `Ray::new(origin, direction)` rejects non-finite coordinates and zero-length directions (`PhysicsError::InvalidParameter { field: "ray.direction" }`).
- `max_dist < 0.0` or non-finite returns an error.
- Analytic ray intersections supported for `Sphere`, `Plane`, `Aabb`, `Obb`, and `Capsule` (multi-sample segment projection for grazing hits).

## Known Limitations

- Queries currently scan collider slots linearly with AABB early-out (fast for `<= 1,000` bodies — `500` rays in `6.339 ms` on Ryzen 7 5825U). Adding a BVH acceleration structure is recommended once world scenes exceed several thousand static colliders.

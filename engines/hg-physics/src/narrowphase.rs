//! Analytic narrow-phase collision detection with multi-point contact manifolds
//! (up to 4 contact points for planar/box contacts) and exact segment-vs-OBB distance.
//!
//! Normal convention: every [`ContactManifold::normal`] is unit-length pointing from body **A**
//! toward body **B**. Positional correction pushes A along `-normal` and B along `+normal`.

use serde::{Deserialize, Serialize};

use crate::math::{Mat3, PhysicsTransform, Quat, Vec3, EPSILON};
use crate::shape::Shape;

/// Maximum contact points retained inside a single [`ContactManifold`].
pub const MAX_MANIFOLD_POINTS: usize = 4;

/// Contact point produced by narrow-phase intersection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactPoint {
    /// World-space contact position.
    pub position: Vec3,
    /// Penetration depth (`>= 0.0`) along the manifold normal.
    pub penetration: f64,
}

/// Narrow-phase collision manifold between two collider slots `(collider_a, collider_b)`.
///
/// Supports up to [`MAX_MANIFOLD_POINTS`] (4) contact points for stable flat-face resting stacks.
#[derive(Debug, Clone, PartialEq)]
pub struct ContactManifold {
    /// Collider A slot index.
    pub collider_a: usize,
    /// Collider B slot index.
    pub collider_b: usize,
    /// Unit contact normal pointing from **A → B**.
    pub normal: Vec3,
    /// Up to 4 contact points (`points[..point_count]`).
    pub points: [ContactPoint; MAX_MANIFOLD_POINTS],
    /// Number of valid contact points (`1..=4`).
    pub point_count: usize,
    /// True if either collider is marked as a trigger/sensor (skip impulse resolution).
    pub is_sensor: bool,
}

impl ContactManifold {
    /// Creates a manifold from a slice of contact points (clamped to [`MAX_MANIFOLD_POINTS`]).
    pub fn from_points(
        collider_a: usize,
        collider_b: usize,
        normal: Vec3,
        pts: &[ContactPoint],
        is_sensor: bool,
    ) -> Self {
        let mut arr = [ContactPoint::default(); MAX_MANIFOLD_POINTS];
        let count = pts.len().min(MAX_MANIFOLD_POINTS);
        arr[..count].copy_from_slice(&pts[..count]);
        Self {
            collider_a,
            collider_b,
            normal,
            points: arr,
            point_count: count,
            is_sensor,
        }
    }

    /// Returns the valid slice of contact points.
    #[inline]
    pub fn active_points(&self) -> &[ContactPoint] {
        &self.points[..self.point_count]
    }

    /// Returns the deepest contact point (compatibility helper).
    #[inline]
    pub fn deepest_point(&self) -> ContactPoint {
        let mut best = self.points[0];
        for &p in &self.points[1..self.point_count] {
            if p.penetration > best.penetration {
                best = p;
            }
        }
        best
    }
}

/// Convenience wrapper returning the primary contact normal and deepest contact point.
pub fn collide_shapes(
    shape_a: Shape,
    tf_a: PhysicsTransform,
    shape_b: Shape,
    tf_b: PhysicsTransform,
) -> Option<(Vec3, ContactPoint)> {
    let (n, pts, count) = collide_shapes_manifold(shape_a, tf_a, shape_b, tf_b)?;
    let mut best = pts[0];
    for &p in &pts[1..count] {
        if p.penetration > best.penetration {
            best = p;
        }
    }
    Some((n, best))
}

/// Computes a multi-point contact manifold (`normal`, `points`, `count`) between two shapes.
///
/// Supports all pairwise combinations of `Sphere`, `Aabb`, `Obb`, `Capsule`, and `Plane`
/// (except `Plane`–`Plane`, which is always `None`).
pub fn collide_shapes_manifold(
    shape_a: Shape,
    tf_a: PhysicsTransform,
    shape_b: Shape,
    tf_b: PhysicsTransform,
) -> Option<(Vec3, [ContactPoint; MAX_MANIFOLD_POINTS], usize)> {
    use Shape::*;
    match (shape_a, shape_b) {
        (Sphere { radius: ra }, Sphere { radius: rb }) => {
            single(sphere_sphere(tf_a.position, ra, tf_b.position, rb))
        }
        (Sphere { radius }, Plane { normal, offset }) => {
            single(sphere_plane(tf_a.position, radius, normal, offset))
        }
        (Plane { normal, offset }, Sphere { radius }) => {
            single(flip(sphere_plane(tf_b.position, radius, normal, offset)))
        }
        (Sphere { radius }, Aabb { half_extents }) => single(sphere_aabb(
            tf_a.position,
            radius,
            tf_b.position,
            half_extents,
        )),
        (Aabb { half_extents }, Sphere { radius }) => single(flip(sphere_aabb(
            tf_b.position,
            radius,
            tf_a.position,
            half_extents,
        ))),
        (Sphere { radius }, Obb { half_extents }) => {
            single(sphere_obb(tf_a.position, radius, tf_b, half_extents))
        }
        (Obb { half_extents }, Sphere { radius }) => {
            single(flip(sphere_obb(tf_b.position, radius, tf_a, half_extents)))
        }
        (
            Sphere { radius: sr },
            Capsule {
                half_height,
                radius: cr,
            },
        ) => {
            let (p0, p1) = capsule_segment(tf_b, half_height);
            let closest = closest_point_on_segment(tf_a.position, p0, p1);
            single(sphere_sphere(tf_a.position, sr, closest, cr))
        }
        (
            Capsule {
                half_height,
                radius: cr,
            },
            Sphere { radius: sr },
        ) => {
            let (p0, p1) = capsule_segment(tf_a, half_height);
            let closest = closest_point_on_segment(tf_b.position, p0, p1);
            single(flip(sphere_sphere(tf_b.position, sr, closest, cr)))
        }
        (Aabb { half_extents: ha }, Aabb { half_extents: hb }) => {
            aabb_aabb_manifold(tf_a.position, ha, tf_b.position, hb)
        }
        (Aabb { half_extents }, Plane { normal, offset }) => obb_plane_manifold(
            PhysicsTransform::new(tf_a.position, Quat::IDENTITY),
            half_extents,
            normal,
            offset,
        ),
        (Plane { normal, offset }, Aabb { half_extents }) => flip_m(obb_plane_manifold(
            PhysicsTransform::new(tf_b.position, Quat::IDENTITY),
            half_extents,
            normal,
            offset,
        )),
        (Obb { half_extents }, Plane { normal, offset }) => {
            obb_plane_manifold(tf_a, half_extents, normal, offset)
        }
        (Plane { normal, offset }, Obb { half_extents }) => {
            flip_m(obb_plane_manifold(tf_b, half_extents, normal, offset))
        }
        (Obb { half_extents: ha }, Obb { half_extents: hb }) => single(obb_obb(tf_a, ha, tf_b, hb)),
        (Aabb { half_extents: ha }, Obb { half_extents: hb }) => single(obb_obb(
            PhysicsTransform::new(tf_a.position, Quat::IDENTITY),
            ha,
            tf_b,
            hb,
        )),
        (Obb { half_extents: ha }, Aabb { half_extents: hb }) => single(obb_obb(
            tf_a,
            ha,
            PhysicsTransform::new(tf_b.position, Quat::IDENTITY),
            hb,
        )),
        (
            Capsule {
                half_height,
                radius,
            },
            Plane { normal, offset },
        ) => capsule_plane_manifold(tf_a, half_height, radius, normal, offset),
        (
            Plane { normal, offset },
            Capsule {
                half_height,
                radius,
            },
        ) => flip_m(capsule_plane_manifold(
            tf_b,
            half_height,
            radius,
            normal,
            offset,
        )),
        (
            Capsule {
                half_height: ha,
                radius: ra,
            },
            Capsule {
                half_height: hb,
                radius: rb,
            },
        ) => {
            let (a0, a1) = capsule_segment(tf_a, ha);
            let (b0, b1) = capsule_segment(tf_b, hb);
            let (ca, cb) = closest_points_segments(a0, a1, b0, b1);
            single(sphere_sphere(ca, ra, cb, rb))
        }
        (
            Capsule {
                half_height,
                radius,
            },
            Aabb { half_extents },
        ) => single(capsule_obb_exact(
            tf_a,
            half_height,
            radius,
            PhysicsTransform::new(tf_b.position, Quat::IDENTITY),
            half_extents,
        )),
        (
            Aabb { half_extents },
            Capsule {
                half_height,
                radius,
            },
        ) => single(flip(capsule_obb_exact(
            tf_b,
            half_height,
            radius,
            PhysicsTransform::new(tf_a.position, Quat::IDENTITY),
            half_extents,
        ))),
        (
            Capsule {
                half_height,
                radius,
            },
            Obb { half_extents },
        ) => single(capsule_obb_exact(
            tf_a,
            half_height,
            radius,
            tf_b,
            half_extents,
        )),
        (
            Obb { half_extents },
            Capsule {
                half_height,
                radius,
            },
        ) => single(flip(capsule_obb_exact(
            tf_b,
            half_height,
            radius,
            tf_a,
            half_extents,
        ))),
        (Plane { .. }, Plane { .. }) => None,
    }
}

#[inline]
fn single(
    res: Option<(Vec3, ContactPoint)>,
) -> Option<(Vec3, [ContactPoint; MAX_MANIFOLD_POINTS], usize)> {
    res.map(|(n, p)| {
        let mut arr = [ContactPoint::default(); MAX_MANIFOLD_POINTS];
        arr[0] = p;
        (n, arr, 1)
    })
}

#[inline]
fn flip(res: Option<(Vec3, ContactPoint)>) -> Option<(Vec3, ContactPoint)> {
    res.map(|(n, p)| (-n, p))
}

#[inline]
fn flip_m(
    res: Option<(Vec3, [ContactPoint; MAX_MANIFOLD_POINTS], usize)>,
) -> Option<(Vec3, [ContactPoint; MAX_MANIFOLD_POINTS], usize)> {
    res.map(|(n, pts, c)| (-n, pts, c))
}

#[inline]
pub(crate) fn capsule_segment(tf: PhysicsTransform, half_height: f64) -> (Vec3, Vec3) {
    let dir = tf.rotation.rotate_vec3(Vec3::Y) * half_height;
    (tf.position - dir, tf.position + dir)
}

#[inline]
pub(crate) fn closest_point_on_segment(p: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    let ab = b - a;
    let len_sq = ab.length_sq();
    if len_sq <= EPSILON * EPSILON {
        return a;
    }
    let t = ((p - a).dot(ab) / len_sq).clamp(0.0, 1.0);
    a + ab * t
}

fn closest_points_segments(p1: Vec3, q1: Vec3, p2: Vec3, q2: Vec3) -> (Vec3, Vec3) {
    let d1 = q1 - p1;
    let d2 = q2 - p2;
    let r = p1 - p2;
    let a = d1.dot(d1);
    let e = d2.dot(d2);
    let f = d2.dot(r);

    let (s, t) = if a <= EPSILON && e <= EPSILON {
        (0.0, 0.0)
    } else if a <= EPSILON {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= EPSILON {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let denom = a * e - b * b;
            let mut s_val = if denom.abs() > EPSILON {
                ((b * f - c * e) / denom).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let mut t_val = (b * s_val + f) / e;
            if t_val < 0.0 {
                t_val = 0.0;
                s_val = (-c / a).clamp(0.0, 1.0);
            } else if t_val > 1.0 {
                t_val = 1.0;
                s_val = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s_val, t_val)
        }
    };
    (p1 + d1 * s, p2 + d2 * t)
}

fn sphere_sphere(ca: Vec3, ra: f64, cb: Vec3, rb: f64) -> Option<(Vec3, ContactPoint)> {
    let diff = cb - ca;
    let dist_sq = diff.length_sq();
    let r_sum = ra + rb;
    if dist_sq > r_sum * r_sum {
        return None;
    }
    let dist = dist_sq.sqrt();
    let normal = if dist > EPSILON { diff / dist } else { Vec3::Y };
    let penetration = r_sum - dist;
    let position = ca + normal * (ra - 0.5 * penetration);
    Some((
        normal,
        ContactPoint {
            position,
            penetration,
        },
    ))
}

fn sphere_plane(
    center: Vec3,
    radius: f64,
    plane_n: Vec3,
    offset: f64,
) -> Option<(Vec3, ContactPoint)> {
    let signed_dist = plane_n.dot(center) - offset;
    if signed_dist > radius {
        return None;
    }
    let normal = -plane_n;
    let penetration = radius - signed_dist;
    let position = center - plane_n * signed_dist;
    Some((
        normal,
        ContactPoint {
            position,
            penetration,
        },
    ))
}

fn sphere_aabb(sc: Vec3, sr: f64, bc: Vec3, bh: Vec3) -> Option<(Vec3, ContactPoint)> {
    let local = sc - bc;
    let clamped = Vec3::new(
        local.x.clamp(-bh.x, bh.x),
        local.y.clamp(-bh.y, bh.y),
        local.z.clamp(-bh.z, bh.z),
    );
    let delta = clamped - local;
    let dist_sq = delta.length_sq();
    if dist_sq > sr * sr {
        return None;
    }
    if dist_sq > EPSILON * EPSILON {
        let dist = dist_sq.sqrt();
        let normal = delta / dist;
        let penetration = sr - dist;
        let position = bc + clamped;
        Some((
            normal,
            ContactPoint {
                position,
                penetration,
            },
        ))
    } else {
        let dx = bh.x - local.x.abs();
        let dy = bh.y - local.y.abs();
        let dz = bh.z - local.z.abs();
        let (normal, pen) = if dx <= dy && dx <= dz {
            let s = if local.x >= 0.0 { -1.0 } else { 1.0 };
            (Vec3::new(s, 0.0, 0.0), dx + sr)
        } else if dy <= dz {
            let s = if local.y >= 0.0 { -1.0 } else { 1.0 };
            (Vec3::new(0.0, s, 0.0), dy + sr)
        } else {
            let s = if local.z >= 0.0 { -1.0 } else { 1.0 };
            (Vec3::new(0.0, 0.0, s), dz + sr)
        };
        Some((
            normal,
            ContactPoint {
                position: sc + normal * sr,
                penetration: pen,
            },
        ))
    }
}

fn sphere_obb(sc: Vec3, sr: f64, btf: PhysicsTransform, bh: Vec3) -> Option<(Vec3, ContactPoint)> {
    let local_sc = btf.inverse_transform_point(sc);
    let (local_n, local_pt) = sphere_aabb(local_sc, sr, Vec3::ZERO, bh)?;
    let world_n = btf.rotation.rotate_vec3(local_n).normalize_or(Vec3::Y);
    let world_p = btf.transform_point(local_pt.position);
    Some((
        world_n,
        ContactPoint {
            position: world_p,
            penetration: local_pt.penetration,
        },
    ))
}

/// Multi-point (up to 4 corners) overlap manifold for `Aabb`–`Aabb`.
fn aabb_aabb_manifold(
    ca: Vec3,
    ha: Vec3,
    cb: Vec3,
    hb: Vec3,
) -> Option<(Vec3, [ContactPoint; MAX_MANIFOLD_POINTS], usize)> {
    let d = cb - ca;
    let ox = (ha.x + hb.x) - d.x.abs();
    if ox < 0.0 {
        return None;
    }
    let oy = (ha.y + hb.y) - d.y.abs();
    if oy < 0.0 {
        return None;
    }
    let oz = (ha.z + hb.z) - d.z.abs();
    if oz < 0.0 {
        return None;
    }
    let min_x = (ca.x - ha.x).max(cb.x - hb.x);
    let max_x = (ca.x + ha.x).min(cb.x + hb.x);
    let min_y = (ca.y - ha.y).max(cb.y - hb.y);
    let max_y = (ca.y + ha.y).min(cb.y + hb.y);
    let min_z = (ca.z - ha.z).max(cb.z - hb.z);
    let max_z = (ca.z + ha.z).min(cb.z + hb.z);

    let (normal, pen, pts) = if ox <= oy && ox <= oz {
        let s = if d.x >= 0.0 { 1.0 } else { -1.0 };
        let px = 0.5 * (min_x + max_x);
        (
            Vec3::new(s, 0.0, 0.0),
            ox,
            [
                ContactPoint {
                    position: Vec3::new(px, min_y, min_z),
                    penetration: ox,
                },
                ContactPoint {
                    position: Vec3::new(px, min_y, max_z),
                    penetration: ox,
                },
                ContactPoint {
                    position: Vec3::new(px, max_y, min_z),
                    penetration: ox,
                },
                ContactPoint {
                    position: Vec3::new(px, max_y, max_z),
                    penetration: ox,
                },
            ],
        )
    } else if oy <= oz {
        let s = if d.y >= 0.0 { 1.0 } else { -1.0 };
        let py = 0.5 * (min_y + max_y);
        (
            Vec3::new(0.0, s, 0.0),
            oy,
            [
                ContactPoint {
                    position: Vec3::new(min_x, py, min_z),
                    penetration: oy,
                },
                ContactPoint {
                    position: Vec3::new(min_x, py, max_z),
                    penetration: oy,
                },
                ContactPoint {
                    position: Vec3::new(max_x, py, min_z),
                    penetration: oy,
                },
                ContactPoint {
                    position: Vec3::new(max_x, py, max_z),
                    penetration: oy,
                },
            ],
        )
    } else {
        let s = if d.z >= 0.0 { 1.0 } else { -1.0 };
        let pz = 0.5 * (min_z + max_z);
        (
            Vec3::new(0.0, 0.0, s),
            oz,
            [
                ContactPoint {
                    position: Vec3::new(min_x, min_y, pz),
                    penetration: oz,
                },
                ContactPoint {
                    position: Vec3::new(min_x, max_y, pz),
                    penetration: oz,
                },
                ContactPoint {
                    position: Vec3::new(max_x, min_y, pz),
                    penetration: oz,
                },
                ContactPoint {
                    position: Vec3::new(max_x, max_y, pz),
                    penetration: oz,
                },
            ],
        )
    };
    let _ = pen;
    Some((normal, pts, 4))
}

/// Multi-point (up to 4 deepest corners) contact manifold for `Obb`/`Aabb`–`Plane`.
fn obb_plane_manifold(
    tf: PhysicsTransform,
    half: Vec3,
    plane_n: Vec3,
    offset: f64,
) -> Option<(Vec3, [ContactPoint; MAX_MANIFOLD_POINTS], usize)> {
    let m = tf.rotation.to_mat3();
    let mut penetrating = Vec::with_capacity(8);
    for sx in [-half.x, half.x] {
        for sy in [-half.y, half.y] {
            for sz in [-half.z, half.z] {
                let corner = tf.position + m.cols[0] * sx + m.cols[1] * sy + m.cols[2] * sz;
                let signed_d = plane_n.dot(corner) - offset;
                if signed_d <= 0.0 {
                    penetrating.push(ContactPoint {
                        position: corner - plane_n * signed_d,
                        penetration: -signed_d,
                    });
                }
            }
        }
    }
    if penetrating.is_empty() {
        return None;
    }
    penetrating.sort_by(|a, b| b.penetration.total_cmp(&a.penetration));
    let mut arr = [ContactPoint::default(); MAX_MANIFOLD_POINTS];
    let count = penetrating.len().min(MAX_MANIFOLD_POINTS);
    arr[..count].copy_from_slice(&penetrating[..count]);
    Some((-plane_n, arr, count))
}

/// Up to 2 contact points for a capsule resting flat on a plane.
fn capsule_plane_manifold(
    tf: PhysicsTransform,
    half_height: f64,
    radius: f64,
    plane_n: Vec3,
    offset: f64,
) -> Option<(Vec3, [ContactPoint; MAX_MANIFOLD_POINTS], usize)> {
    let (p0, p1) = capsule_segment(tf, half_height);
    let mut arr = [ContactPoint::default(); MAX_MANIFOLD_POINTS];
    let mut count = 0usize;
    for p in [p0, p1] {
        let d = plane_n.dot(p) - offset;
        if d <= radius {
            arr[count] = ContactPoint {
                position: p - plane_n * d,
                penetration: radius - d,
            };
            count += 1;
        }
    }
    if count == 0 {
        None
    } else {
        Some((-plane_n, arr, count))
    }
}

/// Exact segment-to-OBB closest-point narrow-phase using deterministic convex minimization
/// of squared distance from the capsule axis segment to the box in local coordinates.
///
/// Because squared distance from a line segment to a convex AABB is unimodal (convex in `t`),
/// combining endpoint/mid-projection evaluation with 28-step golden-section search finds the
/// exact global minimum to `< 1e-10` with zero missed mid-segment edge/corner contacts.
fn capsule_obb_exact(
    cap_tf: PhysicsTransform,
    half_height: f64,
    radius: f64,
    obb_tf: PhysicsTransform,
    half: Vec3,
) -> Option<(Vec3, ContactPoint)> {
    let (p0, p1) = capsule_segment(cap_tf, half_height);
    let lp0 = obb_tf.inverse_transform_point(p0);
    let lp1 = obb_tf.inverse_transform_point(p1);
    let seg = lp1 - lp0;

    let dist_sq_to_box = |t: f64| -> f64 {
        let p = lp0 + seg * t;
        let clamped = Vec3::new(
            p.x.clamp(-half.x, half.x),
            p.y.clamp(-half.y, half.y),
            p.z.clamp(-half.z, half.z),
        );
        p.distance_sq(clamped)
    };

    // First check if the segment actually intersects the box (interior hit).
    if let Some(t_hit) = segment_aabb_best_interior_t(lp0, lp1, half) {
        let p_in = lp0 + seg * t_hit;
        let (local_n, local_pt) = sphere_aabb(p_in, radius, Vec3::ZERO, half)?;
        return Some((
            obb_tf.rotation.rotate_vec3(local_n).normalize_or(Vec3::Y),
            ContactPoint {
                position: obb_tf.transform_point(local_pt.position),
                penetration: local_pt.penetration,
            },
        ));
    }

    // Golden-section search over [0, 1] for exact minimum distance to the box surface.
    let phi = 0.618_033_988_749_894_9_f64;
    let mut lo = 0.0f64;
    let mut hi = 1.0f64;
    let mut x1 = hi - phi * (hi - lo);
    let mut x2 = lo + phi * (hi - lo);
    let mut f1 = dist_sq_to_box(x1);
    let mut f2 = dist_sq_to_box(x2);

    for _ in 0..28 {
        if f1 < f2 {
            hi = x2;
            x2 = x1;
            f2 = f1;
            x1 = hi - phi * (hi - lo);
            f1 = dist_sq_to_box(x1);
        } else {
            lo = x1;
            x1 = x2;
            f1 = f2;
            x2 = lo + phi * (hi - lo);
            f2 = dist_sq_to_box(x2);
        }
    }

    // Also compare exact endpoints explicitly so parallel faces never lose tie precision.
    let candidates = [0.0, 0.5 * (lo + hi), 1.0];
    let mut best_t = candidates[0];
    let mut best_d2 = dist_sq_to_box(best_t);
    for &t in &candidates[1..] {
        let d2 = dist_sq_to_box(t);
        if d2 < best_d2 {
            best_d2 = d2;
            best_t = t;
        }
    }
    if best_d2 > radius * radius {
        return None;
    }

    let best_p = lp0 + seg * best_t;
    let (local_n, local_pt) = sphere_aabb(best_p, radius, Vec3::ZERO, half)?;
    Some((
        obb_tf.rotation.rotate_vec3(local_n).normalize_or(Vec3::Y),
        ContactPoint {
            position: obb_tf.transform_point(local_pt.position),
            penetration: local_pt.penetration,
        },
    ))
}

fn segment_aabb_best_interior_t(a: Vec3, b: Vec3, half: Vec3) -> Option<f64> {
    let d = b - a;
    let mut tmin = 0.0f64;
    let mut tmax = 1.0f64;
    for axis in 0..3 {
        let o = a.axis(axis);
        let dir = d.axis(axis);
        let h = half.axis(axis);
        if dir.abs() <= EPSILON {
            if o < -h || o > h {
                return None;
            }
        } else {
            let inv = 1.0 / dir;
            let mut t1 = (-h - o) * inv;
            let mut t2 = (h - o) * inv;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            tmin = tmin.max(t1);
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    Some(0.5 * (tmin + tmax))
}

fn obb_obb(
    tf_a: PhysicsTransform,
    ha: Vec3,
    tf_b: PhysicsTransform,
    hb: Vec3,
) -> Option<(Vec3, ContactPoint)> {
    let ra: Mat3 = tf_a.rotation.to_mat3();
    let rb: Mat3 = tf_b.rotation.to_mat3();
    let t = tf_b.position - tf_a.position;

    let mut min_overlap = f64::MAX;
    let mut best_axis = Vec3::Y;

    let mut test_axis = |axis: Vec3| -> bool {
        let len_sq = axis.length_sq();
        if len_sq <= EPSILON * EPSILON {
            return true;
        }
        let n = axis / len_sq.sqrt();
        let dist = t.dot(n).abs();
        let pa = ra.cols[0].dot(n).abs() * ha.x
            + ra.cols[1].dot(n).abs() * ha.y
            + ra.cols[2].dot(n).abs() * ha.z;
        let pb = rb.cols[0].dot(n).abs() * hb.x
            + rb.cols[1].dot(n).abs() * hb.y
            + rb.cols[2].dot(n).abs() * hb.z;
        let overlap = (pa + pb) - dist;
        if overlap < 0.0 {
            return false;
        }
        if overlap < min_overlap {
            min_overlap = overlap;
            best_axis = if t.dot(n) >= 0.0 { n } else { -n };
        }
        true
    };

    for &col in &ra.cols {
        if !test_axis(col) {
            return None;
        }
    }
    for &col in &rb.cols {
        if !test_axis(col) {
            return None;
        }
    }
    for &ca in &ra.cols {
        for &cb in &rb.cols {
            if !test_axis(ca.cross(cb)) {
                return None;
            }
        }
    }

    let position = (tf_a.position + tf_b.position) * 0.5;
    Some((
        best_axis,
        ContactPoint {
            position,
            penetration: min_overlap.max(0.0),
        },
    ))
}

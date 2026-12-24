//! Analytic narrow-phase collision detection and contact-manifold generation.
//!
//! Normal convention: every [`ContactManifold::normal`] is unit-length pointing from body **A**
//! toward body **B**. Positional correction pushes A along `-normal` and B along `+normal`.

use serde::{Deserialize, Serialize};

use crate::math::{Mat3, PhysicsTransform, Vec3, EPSILON};
use crate::shape::Shape;

/// Contact point produced by narrow-phase intersection.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactPoint {
    /// World-space contact position.
    pub position: Vec3,
    /// Penetration depth (`>= 0.0`) along the manifold normal.
    pub penetration: f64,
}

/// Narrow-phase collision manifold between two collider slots `(collider_a, collider_b)`.
#[derive(Debug, Clone, PartialEq)]
pub struct ContactManifold {
    /// Collider A slot index.
    pub collider_a: usize,
    /// Collider B slot index.
    pub collider_b: usize,
    /// Unit contact normal pointing from **A → B**.
    pub normal: Vec3,
    /// Contact point (single representative contact for Phase 5 solver stability).
    pub point: ContactPoint,
    /// True if either collider is marked as a trigger/sensor (skip impulse resolution).
    pub is_sensor: bool,
}

/// Computes a contact manifold between `shape_a` at `tf_a` and `shape_b` at `tf_b`, if overlapping.
///
/// Supports all pairwise combinations of `Sphere`, `Aabb`, `Obb`, `Capsule`, and `Plane`
/// (except `Plane`-`Plane`, which is always `None`).
pub fn collide_shapes(
    shape_a: Shape,
    tf_a: PhysicsTransform,
    shape_b: Shape,
    tf_b: PhysicsTransform,
) -> Option<(Vec3, ContactPoint)> {
    use Shape::*;
    match (shape_a, shape_b) {
        (Sphere { radius: ra }, Sphere { radius: rb }) => {
            sphere_sphere(tf_a.position, ra, tf_b.position, rb)
        }
        (Sphere { radius }, Plane { normal, offset }) => {
            sphere_plane(tf_a.position, radius, normal, offset)
        }
        (Plane { normal, offset }, Sphere { radius }) => {
            flip(sphere_plane(tf_b.position, radius, normal, offset))
        }
        (Sphere { radius }, Aabb { half_extents }) => {
            sphere_aabb(tf_a.position, radius, tf_b.position, half_extents)
        }
        (Aabb { half_extents }, Sphere { radius }) => flip(sphere_aabb(
            tf_b.position,
            radius,
            tf_a.position,
            half_extents,
        )),
        (Sphere { radius }, Obb { half_extents }) => {
            sphere_obb(tf_a.position, radius, tf_b, half_extents)
        }
        (Obb { half_extents }, Sphere { radius }) => {
            flip(sphere_obb(tf_b.position, radius, tf_a, half_extents))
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
            sphere_sphere(tf_a.position, sr, closest, cr)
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
            flip(sphere_sphere(tf_b.position, sr, closest, cr))
        }
        (Aabb { half_extents: ha }, Aabb { half_extents: hb }) => {
            aabb_aabb(tf_a.position, ha, tf_b.position, hb)
        }
        (Aabb { half_extents }, Plane { normal, offset }) => obb_plane(
            PhysicsTransform::new(tf_a.position, crate::math::Quat::IDENTITY),
            half_extents,
            normal,
            offset,
        ),
        (Plane { normal, offset }, Aabb { half_extents }) => flip(obb_plane(
            PhysicsTransform::new(tf_b.position, crate::math::Quat::IDENTITY),
            half_extents,
            normal,
            offset,
        )),
        (Obb { half_extents }, Plane { normal, offset }) => {
            obb_plane(tf_a, half_extents, normal, offset)
        }
        (Plane { normal, offset }, Obb { half_extents }) => {
            flip(obb_plane(tf_b, half_extents, normal, offset))
        }
        (Obb { half_extents: ha }, Obb { half_extents: hb }) => obb_obb(tf_a, ha, tf_b, hb),
        (Aabb { half_extents: ha }, Obb { half_extents: hb }) => obb_obb(
            PhysicsTransform::new(tf_a.position, crate::math::Quat::IDENTITY),
            ha,
            tf_b,
            hb,
        ),
        (Obb { half_extents: ha }, Aabb { half_extents: hb }) => obb_obb(
            tf_a,
            ha,
            PhysicsTransform::new(tf_b.position, crate::math::Quat::IDENTITY),
            hb,
        ),
        (
            Capsule {
                half_height,
                radius,
            },
            Plane { normal, offset },
        ) => capsule_plane(tf_a, half_height, radius, normal, offset),
        (
            Plane { normal, offset },
            Capsule {
                half_height,
                radius,
            },
        ) => flip(capsule_plane(tf_b, half_height, radius, normal, offset)),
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
            sphere_sphere(ca, ra, cb, rb)
        }
        (
            Capsule {
                half_height,
                radius,
            },
            Aabb { half_extents },
        ) => capsule_obb(
            tf_a,
            half_height,
            radius,
            PhysicsTransform::new(tf_b.position, crate::math::Quat::IDENTITY),
            half_extents,
        ),
        (
            Aabb { half_extents },
            Capsule {
                half_height,
                radius,
            },
        ) => flip(capsule_obb(
            tf_b,
            half_height,
            radius,
            PhysicsTransform::new(tf_a.position, crate::math::Quat::IDENTITY),
            half_extents,
        )),
        (
            Capsule {
                half_height,
                radius,
            },
            Obb { half_extents },
        ) => capsule_obb(tf_a, half_height, radius, tf_b, half_extents),
        (
            Obb { half_extents },
            Capsule {
                half_height,
                radius,
            },
        ) => flip(capsule_obb(tf_b, half_height, radius, tf_a, half_extents)),
        (Plane { .. }, Plane { .. }) => None,
    }
}

#[inline]
fn flip(res: Option<(Vec3, ContactPoint)>) -> Option<(Vec3, ContactPoint)> {
    res.map(|(n, p)| (-n, p))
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
    // Plane outward normal points from B(plane) -> A(sphere), so A -> B is `-plane_n`.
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
        // Sphere center lies inside the box: pick minimum-penetration face axis.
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

fn aabb_aabb(ca: Vec3, ha: Vec3, cb: Vec3, hb: Vec3) -> Option<(Vec3, ContactPoint)> {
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
    let (normal, penetration) = if ox <= oy && ox <= oz {
        let s = if d.x >= 0.0 { 1.0 } else { -1.0 };
        (Vec3::new(s, 0.0, 0.0), ox)
    } else if oy <= oz {
        let s = if d.y >= 0.0 { 1.0 } else { -1.0 };
        (Vec3::new(0.0, s, 0.0), oy)
    } else {
        let s = if d.z >= 0.0 { 1.0 } else { -1.0 };
        (Vec3::new(0.0, 0.0, s), oz)
    };
    let min_x = (ca.x - ha.x).max(cb.x - hb.x);
    let max_x = (ca.x + ha.x).min(cb.x + hb.x);
    let min_y = (ca.y - ha.y).max(cb.y - hb.y);
    let max_y = (ca.y + ha.y).min(cb.y + hb.y);
    let min_z = (ca.z - ha.z).max(cb.z - hb.z);
    let max_z = (ca.z + ha.z).min(cb.z + hb.z);
    let position = Vec3::new(
        0.5 * (min_x + max_x),
        0.5 * (min_y + max_y),
        0.5 * (min_z + max_z),
    );
    Some((
        normal,
        ContactPoint {
            position,
            penetration,
        },
    ))
}

fn obb_plane(
    tf: PhysicsTransform,
    half: Vec3,
    plane_n: Vec3,
    offset: f64,
) -> Option<(Vec3, ContactPoint)> {
    let m = tf.rotation.to_mat3();
    let r = m.cols[0].dot(plane_n).abs() * half.x
        + m.cols[1].dot(plane_n).abs() * half.y
        + m.cols[2].dot(plane_n).abs() * half.z;
    let center_dist = plane_n.dot(tf.position) - offset;
    if center_dist > r {
        return None;
    }
    let penetration = r - center_dist;
    // Deepest corner estimate along -plane_n.
    let sx = if m.cols[0].dot(plane_n) >= 0.0 {
        -half.x
    } else {
        half.x
    };
    let sy = if m.cols[1].dot(plane_n) >= 0.0 {
        -half.y
    } else {
        half.y
    };
    let sz = if m.cols[2].dot(plane_n) >= 0.0 {
        -half.z
    } else {
        half.z
    };
    let deepest = tf.position + m.cols[0] * sx + m.cols[1] * sy + m.cols[2] * sz;
    Some((
        -plane_n,
        ContactPoint {
            position: deepest,
            penetration,
        },
    ))
}

fn capsule_plane(
    tf: PhysicsTransform,
    half_height: f64,
    radius: f64,
    plane_n: Vec3,
    offset: f64,
) -> Option<(Vec3, ContactPoint)> {
    let (p0, p1) = capsule_segment(tf, half_height);
    let d0 = plane_n.dot(p0) - offset;
    let d1 = plane_n.dot(p1) - offset;
    let (deepest, min_d) = if d0 <= d1 { (p0, d0) } else { (p1, d1) };
    if min_d > radius {
        return None;
    }
    Some((
        -plane_n,
        ContactPoint {
            position: deepest - plane_n * min_d,
            penetration: radius - min_d,
        },
    ))
}

fn capsule_obb(
    cap_tf: PhysicsTransform,
    half_height: f64,
    radius: f64,
    obb_tf: PhysicsTransform,
    half: Vec3,
) -> Option<(Vec3, ContactPoint)> {
    // Evaluate segment endpoints and closest point to box center projected into OBB local space.
    let (p0, p1) = capsule_segment(cap_tf, half_height);
    let lp0 = obb_tf.inverse_transform_point(p0);
    let lp1 = obb_tf.inverse_transform_point(p1);
    let mid = closest_point_on_segment(Vec3::ZERO, lp0, lp1);
    let candidates = [
        sphere_aabb(lp0, radius, Vec3::ZERO, half),
        sphere_aabb(lp1, radius, Vec3::ZERO, half),
        sphere_aabb(mid, radius, Vec3::ZERO, half),
    ];
    let mut best: Option<(Vec3, ContactPoint)> = None;
    for cand in candidates.into_iter().flatten() {
        if best.is_none_or(|(_, b)| cand.1.penetration > b.penetration) {
            best = Some(cand);
        }
    }
    let (local_n, local_pt) = best?;
    let world_n = obb_tf.rotation.rotate_vec3(local_n).normalize_or(Vec3::Y);
    let world_p = obb_tf.transform_point(local_pt.position);
    Some((
        world_n,
        ContactPoint {
            position: world_p,
            penetration: local_pt.penetration,
        },
    ))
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

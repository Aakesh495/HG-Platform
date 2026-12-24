//! Analytic raycasting, shape overlap queries, and closest-distance queries.

use serde::{Deserialize, Serialize};

use crate::body::BodyId;
use crate::error::{PhysicsError, PhysicsResult};
use crate::math::{validate_finite, PhysicsTransform, Vec3, EPSILON};
use crate::narrowphase::{capsule_segment, closest_point_on_segment};
use crate::shape::{Aabb3, ColliderId, Shape};

/// Validated ray defined by origin and unit direction.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Ray {
    /// Ray origin in world space.
    pub origin: Vec3,
    /// Unit ray direction.
    pub direction: Vec3,
}

impl Ray {
    /// Builds and validates a ray, normalizing `direction`.
    pub fn new(origin: Vec3, direction: Vec3) -> PhysicsResult<Self> {
        origin.validate("ray.origin")?;
        direction.validate("ray.direction")?;
        let Some(unit) = direction.try_normalize() else {
            return Err(PhysicsError::InvalidParameter {
                field: "ray.direction",
                message: "ray direction must be non-zero".to_owned(),
            });
        };
        Ok(Self {
            origin,
            direction: unit,
        })
    }

    /// Evaluates point along the ray at distance `t`.
    #[inline]
    pub fn point_at(self, t: f64) -> Vec3 {
        self.origin + self.direction * t
    }
}

/// Filter options applied to physics spatial queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueryFilter {
    /// Layer bitmask matched against collider membership.
    pub layer_mask: u32,
    /// Whether to include trigger/sensor colliders.
    pub include_sensors: bool,
    /// Whether to include static bodies.
    pub include_static: bool,
}

impl Default for QueryFilter {
    fn default() -> Self {
        Self {
            layer_mask: u32::MAX,
            include_sensors: true,
            include_static: true,
        }
    }
}

/// Closest raycast hit result.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RaycastHit {
    /// Hit body handle.
    pub body: BodyId,
    /// Hit collider handle.
    pub collider: ColliderId,
    /// Distance along the ray (`>= 0.0`).
    pub distance: f64,
    /// World-space impact position.
    pub point: Vec3,
    /// Outward surface normal at impact.
    pub normal: Vec3,
}

/// Shape overlap hit descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverlapHit {
    /// Overlapping body handle.
    pub body: BodyId,
    /// Overlapping collider handle.
    pub collider: ColliderId,
    /// True if the hit collider is a sensor.
    pub is_sensor: bool,
}

/// Closest-distance query result against a collider surface.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DistanceHit {
    /// Closest body handle.
    pub body: BodyId,
    /// Closest collider handle.
    pub collider: ColliderId,
    /// Signed distance (`0.0` when overlapping or touching).
    pub distance: f64,
}

/// Analytic raycast against a single shape at `tf`, returning `(distance, outward_normal)`.
pub fn raycast_shape(
    ray: Ray,
    max_dist: f64,
    shape: Shape,
    tf: PhysicsTransform,
) -> PhysicsResult<Option<(f64, Vec3)>> {
    validate_finite(max_dist, "max_dist")?;
    if max_dist < 0.0 {
        return Err(PhysicsError::InvalidParameter {
            field: "max_dist",
            message: "max_dist must be >= 0.0".to_owned(),
        });
    }
    Ok(raycast_shape_unchecked(ray, max_dist, shape, tf))
}

pub(crate) fn raycast_shape_unchecked(
    ray: Ray,
    max_dist: f64,
    shape: Shape,
    tf: PhysicsTransform,
) -> Option<(f64, Vec3)> {
    match shape {
        Shape::Sphere { radius } => ray_sphere(ray, max_dist, tf.position, radius),
        Shape::Plane { normal, offset } => ray_plane(ray, max_dist, normal, offset),
        Shape::Aabb { half_extents } => {
            let aabb = Aabb3::from_center_half(tf.position, half_extents);
            ray_aabb(ray, max_dist, aabb)
        }
        Shape::Obb { half_extents } => {
            let local_origin = tf.inverse_transform_point(ray.origin);
            let local_dir = tf.rotation.conjugate().rotate_vec3(ray.direction);
            let local_ray = Ray {
                origin: local_origin,
                direction: local_dir,
            };
            let aabb = Aabb3::from_center_half(Vec3::ZERO, half_extents);
            let (t, local_n) = ray_aabb(local_ray, max_dist, aabb)?;
            Some((t, tf.rotation.rotate_vec3(local_n).normalize_or(Vec3::Y)))
        }
        Shape::Capsule {
            half_height,
            radius,
        } => {
            // Sample segment endpoints + closest point to ray to avoid misses on grazing rays.
            let (p0, p1) = capsule_segment(tf, half_height);
            let mut best: Option<(f64, Vec3)> = None;
            for c in [p0, p1, closest_point_on_segment(ray.origin, p0, p1)] {
                if let Some(hit) = ray_sphere(ray, max_dist, c, radius) {
                    if best.is_none_or(|(bt, _)| hit.0 < bt) {
                        best = Some(hit);
                    }
                }
            }
            // Also check point along ray nearest the infinite segment line, clamped to segment.
            let d = p1 - p0;
            let len_sq = d.length_sq();
            if len_sq > EPSILON * EPSILON {
                let d_unit = d / len_sq.sqrt();
                let r_perp = ray.direction - d_unit * ray.direction.dot(d_unit);
                let w = ray.origin - p0;
                let w_perp = w - d_unit * w.dot(d_unit);
                let a = r_perp.dot(r_perp);
                if a > EPSILON * EPSILON {
                    let t_approx = (-w_perp.dot(r_perp) / a).clamp(0.0, max_dist);
                    let pt = ray.point_at(t_approx);
                    let c = closest_point_on_segment(pt, p0, p1);
                    if let Some(hit) = ray_sphere(ray, max_dist, c, radius) {
                        if best.is_none_or(|(bt, _)| hit.0 < bt) {
                            best = Some(hit);
                        }
                    }
                }
            }
            best
        }
    }
}

fn ray_sphere(ray: Ray, max_dist: f64, center: Vec3, radius: f64) -> Option<(f64, Vec3)> {
    let oc = ray.origin - center;
    let b = oc.dot(ray.direction);
    let c = oc.dot(oc) - radius * radius;
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let sqrt_d = disc.sqrt();
    let mut t = -b - sqrt_d;
    if t < 0.0 {
        t = -b + sqrt_d;
        if t < 0.0 {
            return None;
        }
    }
    if t > max_dist {
        return None;
    }
    let hit_pt = ray.point_at(t);
    let n = (hit_pt - center).normalize_or(-ray.direction);
    Some((t, n))
}

fn ray_plane(ray: Ray, max_dist: f64, normal: Vec3, offset: f64) -> Option<(f64, Vec3)> {
    let denom = normal.dot(ray.direction);
    if denom.abs() <= EPSILON {
        return None;
    }
    let t = (offset - normal.dot(ray.origin)) / denom;
    if t < 0.0 || t > max_dist {
        return None;
    }
    let hit_n = if denom < 0.0 { normal } else { -normal };
    Some((t, hit_n))
}

fn ray_aabb(ray: Ray, max_dist: f64, aabb: Aabb3) -> Option<(f64, Vec3)> {
    let mut tmin = 0.0f64;
    let mut tmax = max_dist;
    let mut hit_normal = Vec3::Y;

    for axis in 0..3 {
        let o = ray.origin.axis(axis);
        let d = ray.direction.axis(axis);
        let lo = aabb.min.axis(axis);
        let hi = aabb.max.axis(axis);
        if d.abs() <= EPSILON {
            if o < lo || o > hi {
                return None;
            }
        } else {
            let inv = 1.0 / d;
            let mut t1 = (lo - o) * inv;
            let mut t2 = (hi - o) * inv;
            let mut n = match axis {
                0 => Vec3::new(-1.0, 0.0, 0.0),
                1 => Vec3::new(0.0, -1.0, 0.0),
                _ => Vec3::new(0.0, 0.0, -1.0),
            };
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
                n = -n;
            }
            if t1 > tmin {
                tmin = t1;
                hit_normal = n;
            }
            tmax = tmax.min(t2);
            if tmin > tmax {
                return None;
            }
        }
    }
    if tmin >= 0.0 && tmin <= max_dist {
        Some((tmin, hit_normal))
    } else {
        None
    }
}

/// Computes an unsigned distance lower-bound estimate from `point` to a shape surface
/// (`0.0` when inside or touching).
pub fn distance_point_to_shape(point: Vec3, shape: Shape, tf: PhysicsTransform) -> f64 {
    match shape {
        Shape::Sphere { radius } => (point.distance(tf.position) - radius).max(0.0),
        Shape::Plane { normal, offset } => (normal.dot(point) - offset).max(0.0),
        Shape::Aabb { half_extents } => {
            let local = point - tf.position;
            let q = Vec3::new(
                (local.x.abs() - half_extents.x).max(0.0),
                (local.y.abs() - half_extents.y).max(0.0),
                (local.z.abs() - half_extents.z).max(0.0),
            );
            q.length()
        }
        Shape::Obb { half_extents } => {
            let local = tf.inverse_transform_point(point);
            let q = Vec3::new(
                (local.x.abs() - half_extents.x).max(0.0),
                (local.y.abs() - half_extents.y).max(0.0),
                (local.z.abs() - half_extents.z).max(0.0),
            );
            q.length()
        }
        Shape::Capsule {
            half_height,
            radius,
        } => {
            let (p0, p1) = capsule_segment(tf, half_height);
            let c = closest_point_on_segment(point, p0, p1);
            (point.distance(c) - radius).max(0.0)
        }
    }
}

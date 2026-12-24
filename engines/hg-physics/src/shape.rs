//! Collision shapes, axis-aligned bounds, materials, sensors, and layer/mask filtering.

use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use crate::body::{BodyId, PhysicsMaterial, PhysicsWorldId};
use crate::error::{PhysicsError, PhysicsResult};
use crate::math::{validate_finite, PhysicsTransform, Vec3, EPSILON};

/// Generational, world-scoped handle referencing a collider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ColliderId {
    world_id: PhysicsWorldId,
    index: u32,
    generation: NonZeroU32,
}

impl ColliderId {
    /// Constructs a collider handle from explicit parts.
    pub const fn from_parts(world_id: PhysicsWorldId, index: u32, generation: NonZeroU32) -> Self {
        Self {
            world_id,
            index,
            generation,
        }
    }

    /// Returns the owning physics world ID.
    pub const fn world_id(self) -> PhysicsWorldId {
        self.world_id
    }

    /// Returns the slot index.
    pub const fn index(self) -> u32 {
        self.index
    }

    /// Returns the non-zero generation counter.
    pub const fn generation(self) -> NonZeroU32 {
        self.generation
    }
}

/// Bitmask collision filter determining which layers can collide or match queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollisionFilter {
    /// Bitmask identifying which collision layer(s) this object belongs to.
    pub membership: u32,
    /// Bitmask identifying which collision layer(s) this object interacts with.
    pub mask: u32,
}

impl Default for CollisionFilter {
    fn default() -> Self {
        Self::ALL
    }
}

impl CollisionFilter {
    /// Collides with all 32 layers.
    pub const ALL: Self = Self {
        membership: u32::MAX,
        mask: u32::MAX,
    };

    /// Creates a custom collision filter.
    pub const fn new(membership: u32, mask: u32) -> Self {
        Self { membership, mask }
    }

    /// Returns `true` when both filters mutually permit interaction.
    #[inline]
    pub const fn compatible(self, other: Self) -> bool {
        (self.membership & other.mask) != 0 && (other.membership & self.mask) != 0
    }

    /// Returns `true` when a query mask accepts this collider's membership layers.
    #[inline]
    pub const fn matches_mask(self, query_mask: u32) -> bool {
        (self.membership & query_mask) != 0
    }
}

/// World-space axis-aligned bounding box used for broad-phase acceleration and queries.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Aabb3 {
    /// Minimum corner `(min_x, min_y, min_z)`.
    pub min: Vec3,
    /// Maximum corner `(max_x, max_y, max_z)`.
    pub max: Vec3,
}

impl Aabb3 {
    /// Creates an AABB from validated corners, ordering components automatically.
    pub fn from_points(a: Vec3, b: Vec3) -> Self {
        Self {
            min: a.min(b),
            max: a.max(b),
        }
    }

    /// Creates an AABB centered at `center` with `half_extents`.
    pub fn from_center_half(center: Vec3, half_extents: Vec3) -> Self {
        let h = half_extents.abs();
        Self {
            min: center - h,
            max: center + h,
        }
    }

    /// Returns the center point.
    #[inline]
    pub fn center(self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    /// Returns the half extents.
    #[inline]
    pub fn half_extents(self) -> Vec3 {
        (self.max - self.min) * 0.5
    }

    /// Returns `true` if two AABBs overlap (inclusive boundary).
    #[inline]
    pub fn intersects(self, other: Self) -> bool {
        self.min.x <= other.max.x
            && self.max.x >= other.min.x
            && self.min.y <= other.max.y
            && self.max.y >= other.min.y
            && self.min.z <= other.max.z
            && self.max.z >= other.min.z
    }

    /// Returns `true` if `point` lies inside or on the boundary of the AABB.
    #[inline]
    pub fn contains_point(self, point: Vec3) -> bool {
        point.x >= self.min.x
            && point.x <= self.max.x
            && point.y >= self.min.y
            && point.y <= self.max.y
            && point.z >= self.min.z
            && point.z <= self.max.z
    }

    /// Expands this AABB uniformly by `margin` on all faces.
    #[inline]
    pub fn expanded(self, margin: f64) -> Self {
        let m = Vec3::splat(margin.max(0.0));
        Self {
            min: self.min - m,
            max: self.max + m,
        }
    }

    /// Ray-slab intersection test returning hit distance `t >= 0` within `[0, max_dist]`.
    pub fn raycast(self, origin: Vec3, dir: Vec3, max_dist: f64) -> Option<f64> {
        let mut tmin = 0.0f64;
        let mut tmax = max_dist;
        for axis in 0..3 {
            let o = origin.axis(axis);
            let d = dir.axis(axis);
            let lo = self.min.axis(axis);
            let hi = self.max.axis(axis);
            if d.abs() <= EPSILON {
                if o < lo || o > hi {
                    return None;
                }
            } else {
                let inv = 1.0 / d;
                let mut t1 = (lo - o) * inv;
                let mut t2 = (hi - o) * inv;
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
        if tmin >= 0.0 && tmin <= max_dist {
            Some(tmin)
        } else {
            None
        }
    }
}

/// Supported primitive collision shapes (centered in collider local space).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Shape {
    /// Sphere with `radius > 0`.
    Sphere {
        /// Sphere radius in meters.
        radius: f64,
    },
    /// World-axis-aligned box with positive `half_extents` (ignores body rotation for bounds/tests).
    Aabb {
        /// Half-widths along X, Y, Z in meters.
        half_extents: Vec3,
    },
    /// Oriented box rotating with the owning rigid body.
    Obb {
        /// Half-widths along local X, Y, Z in meters.
        half_extents: Vec3,
    },
    /// Vertical capsule aligned along local Y axis (`half_height >= 0`, `radius > 0`).
    Capsule {
        /// Half-length of the inner cylindrical segment along local Y.
        half_height: f64,
        /// Hemisphere cap radius in meters.
        radius: f64,
    },
    /// Infinite half-space plane defined by unit outward `normal` and signed offset `offset`
    /// (`dot(normal, p) == offset` lies on the plane). Static bodies only.
    Plane {
        /// Outward unit surface normal.
        normal: Vec3,
        /// Signed distance from origin along `normal`.
        offset: f64,
    },
}

impl Shape {
    /// Validates shape dimensions and normalizes plane normals.
    pub fn validate(self) -> PhysicsResult<Self> {
        match self {
            Self::Sphere { radius } => {
                validate_finite(radius, "radius")?;
                if radius <= EPSILON {
                    return Err(PhysicsError::InvalidParameter {
                        field: "radius",
                        message: format!("sphere radius must be > {EPSILON}, got {radius}"),
                    });
                }
                Ok(Self::Sphere { radius })
            }
            Self::Aabb { half_extents } => {
                half_extents.validate("half_extents")?;
                if half_extents.x <= EPSILON
                    || half_extents.y <= EPSILON
                    || half_extents.z <= EPSILON
                {
                    return Err(PhysicsError::InvalidParameter {
                        field: "half_extents",
                        message: "AABB half_extents components must all be > 0".to_owned(),
                    });
                }
                Ok(Self::Aabb { half_extents })
            }
            Self::Obb { half_extents } => {
                half_extents.validate("half_extents")?;
                if half_extents.x <= EPSILON
                    || half_extents.y <= EPSILON
                    || half_extents.z <= EPSILON
                {
                    return Err(PhysicsError::InvalidParameter {
                        field: "half_extents",
                        message: "OBB half_extents components must all be > 0".to_owned(),
                    });
                }
                Ok(Self::Obb { half_extents })
            }
            Self::Capsule {
                half_height,
                radius,
            } => {
                validate_finite(half_height, "half_height")?;
                validate_finite(radius, "radius")?;
                if half_height < 0.0 {
                    return Err(PhysicsError::InvalidParameter {
                        field: "half_height",
                        message: "capsule half_height must be >= 0".to_owned(),
                    });
                }
                if radius <= EPSILON {
                    return Err(PhysicsError::InvalidParameter {
                        field: "radius",
                        message: format!("capsule radius must be > {EPSILON}, got {radius}"),
                    });
                }
                Ok(Self::Capsule {
                    half_height,
                    radius,
                })
            }
            Self::Plane { normal, offset } => {
                normal.validate("normal")?;
                validate_finite(offset, "offset")?;
                let Some(unit) = normal.try_normalize() else {
                    return Err(PhysicsError::InvalidParameter {
                        field: "normal",
                        message: "plane normal must be non-zero".to_owned(),
                    });
                };
                Ok(Self::Plane {
                    normal: unit,
                    offset,
                })
            }
        }
    }

    /// Returns `true` if this shape is an infinite half-space [`Shape::Plane`].
    #[inline]
    pub const fn is_plane(self) -> bool {
        matches!(self, Self::Plane { .. })
    }

    /// Computes the world-space [`Aabb3`] for bounded shapes (`None` for infinite planes).
    pub fn world_aabb(self, tf: PhysicsTransform) -> Option<Aabb3> {
        match self {
            Self::Sphere { radius } => {
                Some(Aabb3::from_center_half(tf.position, Vec3::splat(radius)))
            }
            Self::Aabb { half_extents } => Some(Aabb3::from_center_half(tf.position, half_extents)),
            Self::Obb { half_extents } => {
                let m = tf.rotation.to_mat3();
                let ext = Vec3::new(
                    m.cols[0].x.abs() * half_extents.x
                        + m.cols[1].x.abs() * half_extents.y
                        + m.cols[2].x.abs() * half_extents.z,
                    m.cols[0].y.abs() * half_extents.x
                        + m.cols[1].y.abs() * half_extents.y
                        + m.cols[2].y.abs() * half_extents.z,
                    m.cols[0].z.abs() * half_extents.x
                        + m.cols[1].z.abs() * half_extents.y
                        + m.cols[2].z.abs() * half_extents.z,
                );
                Some(Aabb3::from_center_half(tf.position, ext))
            }
            Self::Capsule {
                half_height,
                radius,
            } => {
                let axis = tf.rotation.rotate_vec3(Vec3::Y) * half_height;
                let a = tf.position + axis;
                let b = tf.position - axis;
                Some(Aabb3::from_points(a, b).expanded(radius))
            }
            Self::Plane { .. } => None,
        }
    }

    /// Computes a reasonable principal diagonal inertia tensor for a uniform-density body.
    pub fn approximate_inertia(self, mass: f64) -> Vec3 {
        let m = mass.max(EPSILON);
        match self {
            Self::Sphere { radius } => Vec3::splat(0.4 * m * radius * radius),
            Self::Aabb { half_extents } | Self::Obb { half_extents } => {
                let x = 2.0 * half_extents.x;
                let y = 2.0 * half_extents.y;
                let z = 2.0 * half_extents.z;
                let f = m / 12.0;
                Vec3::new(
                    f * (y * y + z * z),
                    f * (x * x + z * z),
                    f * (x * x + y * y),
                )
            }
            Self::Capsule {
                half_height,
                radius,
            } => {
                let h = 2.0 * half_height;
                let r2 = radius * radius;
                let iy = (0.5 * m * r2).max(EPSILON);
                let ixz = ((m / 12.0) * (3.0 * r2 + h * h)).max(EPSILON);
                Vec3::new(ixz, iy, ixz)
            }
            Self::Plane { .. } => Vec3::ZERO,
        }
    }
}

/// Validated creation parameters for attaching a collider to a rigid body.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ColliderDescriptor {
    /// Owning rigid body.
    pub body: BodyId,
    /// Primitive collision shape.
    pub shape: Shape,
    /// Local translation relative to the owning body's position.
    pub local_offset: Vec3,
    /// Surface restitution and friction material.
    pub material: PhysicsMaterial,
    /// Layer/mask collision filtering.
    pub filter: CollisionFilter,
    /// When `true`, generates overlap/sensor events without physical contact resolution.
    pub is_sensor: bool,
}

impl ColliderDescriptor {
    /// Builds a default solid collider attached to `body`.
    pub fn new(body: BodyId, shape: Shape) -> Self {
        Self {
            body,
            shape,
            local_offset: Vec3::ZERO,
            material: PhysicsMaterial::default(),
            filter: CollisionFilter::ALL,
            is_sensor: false,
        }
    }

    /// Sets material restitution and friction.
    pub fn with_material(mut self, material: PhysicsMaterial) -> Self {
        self.material = material;
        self
    }

    /// Sets collision layer/mask filter.
    pub fn with_filter(mut self, filter: CollisionFilter) -> Self {
        self.filter = filter;
        self
    }

    /// Marks this collider as a trigger/sensor (no impulse resolution).
    pub fn as_sensor(mut self, is_sensor: bool) -> Self {
        self.is_sensor = is_sensor;
        self
    }

    /// Sets local offset relative to the owning body origin.
    pub fn with_offset(mut self, local_offset: Vec3) -> Self {
        self.local_offset = local_offset;
        self
    }

    /// Validates shape, material, and offset parameters.
    pub fn validate(mut self) -> PhysicsResult<Self> {
        self.shape = self.shape.validate()?;
        self.local_offset.validate("local_offset")?;
        self.material = PhysicsMaterial::new(self.material.restitution, self.material.friction)?;
        Ok(self)
    }
}

/// Stored collider instance bound to an owning [`BodyId`].
#[derive(Debug, Clone, PartialEq)]
pub struct Collider {
    /// Owning rigid body handle.
    pub body: BodyId,
    /// Validated collision shape.
    pub shape: Shape,
    /// Local offset relative to the owning body position.
    pub local_offset: Vec3,
    /// Surface material.
    pub material: PhysicsMaterial,
    /// Layer/mask filter.
    pub filter: CollisionFilter,
    /// Trigger/sensor flag.
    pub is_sensor: bool,
}

impl Collider {
    /// Computes the collider's world transform given its owning body transform.
    #[inline]
    pub fn world_transform(&self, body_tf: PhysicsTransform) -> PhysicsTransform {
        PhysicsTransform::new(
            body_tf.position + body_tf.rotation.rotate_vec3(self.local_offset),
            body_tf.rotation,
        )
    }
}

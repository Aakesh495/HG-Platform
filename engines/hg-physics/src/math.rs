//! Self-contained double-precision math primitives for HG Physics Engine.
//!
//! Coordinate convention:
//! - Right-handed, Y-up (`+X` right, `+Y` up, `+Z` forward/out-of-screen).
//! - SI units: meters (`m`), kilograms (`kg`), seconds (`s`), radians (`rad`).
//! - Quaternions are stored as `(x, y, z, w)` and kept unit-length.

use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

use serde::{Deserialize, Serialize};

use crate::error::{PhysicsError, PhysicsResult};

/// Small epsilon used for geometric normalization and zero-length checks.
pub const EPSILON: f64 = 1e-9;

/// Validates that a scalar is finite.
#[inline]
pub fn validate_finite(value: f64, field: &'static str) -> PhysicsResult<f64> {
    if !value.is_finite() {
        return Err(PhysicsError::NonFiniteValue { field });
    }
    Ok(value)
}

/// 3D vector (`f64`) used for positions, velocities, forces, impulses, and normals.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Vec3 {
    /// X component.
    pub x: f64,
    /// Y component.
    pub y: f64,
    /// Z component.
    pub z: f64,
}

impl Vec3 {
    /// Zero vector `(0, 0, 0)`.
    pub const ZERO: Self = Self::new(0.0, 0.0, 0.0);
    /// Unit X axis `(1, 0, 0)`.
    pub const X: Self = Self::new(1.0, 0.0, 0.0);
    /// Unit Y axis `(0, 1, 0)`.
    pub const Y: Self = Self::new(0.0, 1.0, 0.0);
    /// Unit Z axis `(0, 0, 1)`.
    pub const Z: Self = Self::new(0.0, 0.0, 1.0);

    /// Constructs a new `Vec3`.
    #[inline]
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    /// Splat constructor `(v, v, v)`.
    #[inline]
    pub const fn splat(v: f64) -> Self {
        Self { x: v, y: v, z: v }
    }

    /// Returns `true` when all components are finite.
    #[inline]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }

    /// Rejects NaN/Inf components with [`PhysicsError::NonFiniteValue`].
    #[inline]
    pub fn validate(self, field: &'static str) -> PhysicsResult<Self> {
        if !self.is_finite() {
            return Err(PhysicsError::NonFiniteValue { field });
        }
        Ok(self)
    }

    /// Component-wise minimum.
    #[inline]
    pub fn min(self, rhs: Self) -> Self {
        Self::new(self.x.min(rhs.x), self.y.min(rhs.y), self.z.min(rhs.z))
    }

    /// Component-wise maximum.
    #[inline]
    pub fn max(self, rhs: Self) -> Self {
        Self::new(self.x.max(rhs.x), self.y.max(rhs.y), self.z.max(rhs.z))
    }

    /// Component-wise absolute value.
    #[inline]
    pub fn abs(self) -> Self {
        Self::new(self.x.abs(), self.y.abs(), self.z.abs())
    }

    /// Dot product.
    #[inline]
    pub fn dot(self, rhs: Self) -> f64 {
        self.x * rhs.x + self.y * rhs.y + self.z * rhs.z
    }

    /// Cross product.
    #[inline]
    pub fn cross(self, rhs: Self) -> Self {
        Self::new(
            self.y * rhs.z - self.z * rhs.y,
            self.z * rhs.x - self.x * rhs.z,
            self.x * rhs.y - self.y * rhs.x,
        )
    }

    /// Squared Euclidean length.
    #[inline]
    pub fn length_sq(self) -> f64 {
        self.dot(self)
    }

    /// Euclidean length.
    #[inline]
    pub fn length(self) -> f64 {
        self.length_sq().sqrt()
    }

    /// Squared distance to `other`.
    #[inline]
    pub fn distance_sq(self, other: Self) -> f64 {
        (self - other).length_sq()
    }

    /// Distance to `other`.
    #[inline]
    pub fn distance(self, other: Self) -> f64 {
        self.distance_sq(other).sqrt()
    }

    /// Normalizes the vector, returning `None` if its length is below [`EPSILON`] or non-finite.
    #[inline]
    pub fn try_normalize(self) -> Option<Self> {
        let len = self.length();
        if !len.is_finite() || len <= EPSILON {
            None
        } else {
            Some(self / len)
        }
    }

    /// Normalizes the vector, falling back to `fallback` when degenerate.
    #[inline]
    pub fn normalize_or(self, fallback: Self) -> Self {
        self.try_normalize().unwrap_or(fallback)
    }

    /// Component-wise product.
    #[inline]
    pub fn mul_vec(self, rhs: Self) -> Self {
        Self::new(self.x * rhs.x, self.y * rhs.y, self.z * rhs.z)
    }

    /// Returns axis value (`0` = X, `1` = Y, `2` = Z).
    #[inline]
    pub fn axis(self, idx: usize) -> f64 {
        match idx {
            0 => self.x,
            1 => self.y,
            _ => self.z,
        }
    }

    /// Returns an orthonormal pair `(t1, t2)` perpendicular to a unit normal `self`.
    pub fn orthonormal_basis(self) -> (Self, Self) {
        let helper = if self.x.abs() > 0.577 {
            Self::Y
        } else {
            Self::X
        };
        let t1 = self.cross(helper).normalize_or(Self::Z);
        let t2 = self.cross(t1).normalize_or(Self::Y);
        (t1, t2)
    }
}

impl Add for Vec3 {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y, self.z + rhs.z)
    }
}

impl AddAssign for Vec3 {
    #[inline]
    fn add_assign(&mut self, rhs: Self) {
        self.x += rhs.x;
        self.y += rhs.y;
        self.z += rhs.z;
    }
}

impl Sub for Vec3 {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y, self.z - rhs.z)
    }
}

impl SubAssign for Vec3 {
    #[inline]
    fn sub_assign(&mut self, rhs: Self) {
        self.x -= rhs.x;
        self.y -= rhs.y;
        self.z -= rhs.z;
    }
}

impl Neg for Vec3 {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}

impl Mul<f64> for Vec3 {
    type Output = Self;
    #[inline]
    fn mul(self, rhs: f64) -> Self {
        Self::new(self.x * rhs, self.y * rhs, self.z * rhs)
    }
}

impl Mul<Vec3> for f64 {
    type Output = Vec3;
    #[inline]
    fn mul(self, rhs: Vec3) -> Vec3 {
        Vec3::new(self * rhs.x, self * rhs.y, self * rhs.z)
    }
}

impl Div<f64> for Vec3 {
    type Output = Self;
    #[inline]
    fn div(self, rhs: f64) -> Self {
        Self::new(self.x / rhs, self.y / rhs, self.z / rhs)
    }
}

/// Unit quaternion `(x, y, z, w)` representing 3D rigid-body orientation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quat {
    /// Vector X component.
    pub x: f64,
    /// Vector Y component.
    pub y: f64,
    /// Vector Z component.
    pub z: f64,
    /// Scalar W component.
    pub w: f64,
}

impl Default for Quat {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Quat {
    /// Identity rotation `(0, 0, 0, 1)`.
    pub const IDENTITY: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    };

    /// Constructs a quaternion from raw components.
    #[inline]
    pub const fn new(x: f64, y: f64, z: f64, w: f64) -> Self {
        Self { x, y, z, w }
    }

    /// Creates a unit quaternion rotating `angle_rad` radians around `axis`.
    pub fn from_axis_angle(axis: Vec3, angle_rad: f64) -> PhysicsResult<Self> {
        axis.validate("axis")?;
        validate_finite(angle_rad, "angle_rad")?;
        let Some(unit) = axis.try_normalize() else {
            return Err(PhysicsError::InvalidParameter {
                field: "axis",
                message: "rotation axis must be non-zero".to_owned(),
            });
        };
        let half = 0.5 * angle_rad;
        let (s, c) = half.sin_cos();
        Ok(Self::new(unit.x * s, unit.y * s, unit.z * s, c).normalize_or_identity())
    }

    /// Returns `true` when all components are finite.
    #[inline]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite() && self.w.is_finite()
    }

    /// Validates all components are finite and non-degenerate, returning a unit quaternion.
    pub fn validate_normalized(self, field: &'static str) -> PhysicsResult<Self> {
        if !self.is_finite() {
            return Err(PhysicsError::NonFiniteValue { field });
        }
        let len_sq = self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w;
        if len_sq <= EPSILON * EPSILON {
            return Err(PhysicsError::InvalidParameter {
                field,
                message: "quaternion magnitude must be non-zero".to_owned(),
            });
        }
        let inv = 1.0 / len_sq.sqrt();
        Ok(Self::new(
            self.x * inv,
            self.y * inv,
            self.z * inv,
            self.w * inv,
        ))
    }

    /// Normalizes the quaternion, falling back to [`Self::IDENTITY`] if degenerate.
    #[inline]
    pub fn normalize_or_identity(self) -> Self {
        let len_sq = self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w;
        if !len_sq.is_finite() || len_sq <= EPSILON * EPSILON {
            return Self::IDENTITY;
        }
        let inv = 1.0 / len_sq.sqrt();
        Self::new(self.x * inv, self.y * inv, self.z * inv, self.w * inv)
    }

    /// Returns the conjugate (inverse for unit quaternions).
    #[inline]
    pub fn conjugate(self) -> Self {
        Self::new(-self.x, -self.y, -self.z, self.w)
    }

    /// Quaternion Hamilton product `self * rhs`.
    #[inline]
    pub fn mul_quat(self, rhs: Self) -> Self {
        Self::new(
            self.w * rhs.x + self.x * rhs.w + self.y * rhs.z - self.z * rhs.y,
            self.w * rhs.y - self.x * rhs.z + self.y * rhs.w + self.z * rhs.x,
            self.w * rhs.z + self.x * rhs.y - self.y * rhs.x + self.z * rhs.w,
            self.w * rhs.w - self.x * rhs.x - self.y * rhs.y - self.z * rhs.z,
        )
    }

    /// Rotates vector `v` by this unit quaternion.
    #[inline]
    pub fn rotate_vec3(self, v: Vec3) -> Vec3 {
        let qv = Vec3::new(self.x, self.y, self.z);
        let t = qv.cross(v) * 2.0;
        v + t * self.w + qv.cross(t)
    }

    /// Integrates orientation by angular velocity `omega` over timestep `dt`.
    #[inline]
    pub fn integrate(self, omega: Vec3, dt: f64) -> Self {
        let dq = Self::new(omega.x, omega.y, omega.z, 0.0).mul_quat(self);
        let next = Self::new(
            self.x + 0.5 * dq.x * dt,
            self.y + 0.5 * dq.y * dt,
            self.z + 0.5 * dq.z * dt,
            self.w + 0.5 * dq.w * dt,
        );
        next.normalize_or_identity()
    }

    /// Converts this unit quaternion to a 3x3 rotation matrix (columns = local X, Y, Z axes).
    #[inline]
    pub fn to_mat3(self) -> Mat3 {
        let (x, y, z, w) = (self.x, self.y, self.z, self.w);
        let x2 = x + x;
        let y2 = y + y;
        let z2 = z + z;
        let xx = x * x2;
        let xy = x * y2;
        let xz = x * z2;
        let yy = y * y2;
        let yz = y * z2;
        let zz = z * z2;
        let wx = w * x2;
        let wy = w * y2;
        let wz = w * z2;
        Mat3 {
            cols: [
                Vec3::new(1.0 - (yy + zz), xy + wz, xz - wy),
                Vec3::new(xy - wz, 1.0 - (xx + zz), yz + wx),
                Vec3::new(xz + wy, yz - wx, 1.0 - (xx + yy)),
            ],
        }
    }
}

/// Column-major 3x3 matrix for rotations and world-space inertia tensors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mat3 {
    /// Basis columns `[col_x, col_y, col_z]`.
    pub cols: [Vec3; 3],
}

impl Mat3 {
    /// Identity 3x3 matrix.
    pub const IDENTITY: Self = Self {
        cols: [Vec3::X, Vec3::Y, Vec3::Z],
    };

    /// Constructs a diagonal matrix `(d.x, d.y, d.z)`.
    #[inline]
    pub const fn from_diagonal(d: Vec3) -> Self {
        Self {
            cols: [
                Vec3::new(d.x, 0.0, 0.0),
                Vec3::new(0.0, d.y, 0.0),
                Vec3::new(0.0, 0.0, d.z),
            ],
        }
    }

    /// Matrix transpose.
    #[inline]
    pub fn transpose(self) -> Self {
        Self {
            cols: [
                Vec3::new(self.cols[0].x, self.cols[1].x, self.cols[2].x),
                Vec3::new(self.cols[0].y, self.cols[1].y, self.cols[2].y),
                Vec3::new(self.cols[0].z, self.cols[1].z, self.cols[2].z),
            ],
        }
    }

    /// Matrix-vector multiplication `self * v`.
    #[inline]
    pub fn mul_vec3(self, v: Vec3) -> Vec3 {
        self.cols[0] * v.x + self.cols[1] * v.y + self.cols[2] * v.z
    }

    /// Matrix-matrix multiplication `self * rhs`.
    #[inline]
    pub fn mul_mat3(self, rhs: Self) -> Self {
        Self {
            cols: [
                self.mul_vec3(rhs.cols[0]),
                self.mul_vec3(rhs.cols[1]),
                self.mul_vec3(rhs.cols[2]),
            ],
        }
    }

    /// Transforms a local inverse inertia diagonal `inv_inertia_local` into world space: `R * I^-1 * R^T`.
    #[inline]
    pub fn transform_diag_inertia(self, inv_inertia_local: Vec3) -> Self {
        let diag = Self::from_diagonal(inv_inertia_local);
        self.mul_mat3(diag).mul_mat3(self.transpose())
    }
}

/// Rigid transform pairing world position and unit orientation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhysicsTransform {
    /// World-space translation in meters.
    pub position: Vec3,
    /// Unit orientation quaternion.
    pub rotation: Quat,
}

impl PhysicsTransform {
    /// Identity transform at the origin.
    pub const IDENTITY: Self = Self {
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
    };

    /// Constructs a transform from `position` and `rotation`.
    pub const fn new(position: Vec3, rotation: Quat) -> Self {
        Self { position, rotation }
    }

    /// Transforms a local point into world space.
    #[inline]
    pub fn transform_point(self, local: Vec3) -> Vec3 {
        self.position + self.rotation.rotate_vec3(local)
    }

    /// Transforms a world point into local space.
    #[inline]
    pub fn inverse_transform_point(self, world: Vec3) -> Vec3 {
        self.rotation.conjugate().rotate_vec3(world - self.position)
    }
}

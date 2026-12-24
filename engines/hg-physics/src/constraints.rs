//! Physical constraints (`Distance`, `Fixed`, `Spring`, and `Hinge`) resolved sequentially.

use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use crate::body::{BodyId, BodyKind, PhysicsWorldId, RigidBody};
use crate::error::{PhysicsError, PhysicsResult};
use crate::math::{validate_finite, Quat, Vec3, EPSILON};

/// Generational, world-scoped handle referencing a constraint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ConstraintId {
    world_id: PhysicsWorldId,
    index: u32,
    generation: NonZeroU32,
}

impl ConstraintId {
    /// Constructs a handle from explicit parts.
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

    /// Returns the non-zero generation.
    pub const fn generation(self) -> NonZeroU32 {
        self.generation
    }
}

/// Supported Phase 5 constraint and joint types.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConstraintKind {
    /// Maintains a target distance `rest_length >= 0` between local anchors on bodies A and B.
    Distance {
        /// Local anchor on body A.
        anchor_a: Vec3,
        /// Local anchor on body B.
        anchor_b: Vec3,
        /// Target separation distance in meters (`>= 0.0`).
        rest_length: f64,
    },
    /// Locks body B relative to body A at a constant local offset.
    Fixed {
        /// Desired local position offset from A to B in A's local frame.
        local_offset: Vec3,
    },
    /// Damped Hooke's-law spring between local anchors on bodies A and B.
    Spring {
        /// Local anchor on body A.
        anchor_a: Vec3,
        /// Local anchor on body B.
        anchor_b: Vec3,
        /// Equilibrium length in meters (`>= 0.0`).
        rest_length: f64,
        /// Spring stiffness constant (`N/m`, `>= 0.0`).
        stiffness: f64,
        /// Velocity damping coefficient (`N*s/m`, `>= 0.0`).
        damping: f64,
    },
    /// Revolute hinge joint aligning anchor points and a shared rotation axis.
    Hinge {
        /// Local anchor point on body A.
        anchor_a: Vec3,
        /// Local anchor point on body B.
        anchor_b: Vec3,
        /// Local unit hinge axis on body A.
        axis_a: Vec3,
        /// Local unit hinge axis on body B.
        axis_b: Vec3,
    },
}

impl ConstraintKind {
    /// Validates finite values, non-negative lengths/stiffness, and normalizes hinge axes.
    pub fn validate(self) -> PhysicsResult<Self> {
        match self {
            Self::Distance {
                anchor_a,
                anchor_b,
                rest_length,
            } => {
                anchor_a.validate("anchor_a")?;
                anchor_b.validate("anchor_b")?;
                validate_finite(rest_length, "rest_length")?;
                if rest_length < 0.0 {
                    return Err(PhysicsError::InvalidParameter {
                        field: "rest_length",
                        message: "rest_length must be >= 0.0".to_owned(),
                    });
                }
                Ok(self)
            }
            Self::Fixed { local_offset } => {
                local_offset.validate("local_offset")?;
                Ok(self)
            }
            Self::Spring {
                anchor_a,
                anchor_b,
                rest_length,
                stiffness,
                damping,
            } => {
                anchor_a.validate("anchor_a")?;
                anchor_b.validate("anchor_b")?;
                validate_finite(rest_length, "rest_length")?;
                validate_finite(stiffness, "stiffness")?;
                validate_finite(damping, "damping")?;
                if rest_length < 0.0 || stiffness < 0.0 || damping < 0.0 {
                    return Err(PhysicsError::InvalidParameter {
                        field: "spring",
                        message: "rest_length, stiffness, and damping must be >= 0.0".to_owned(),
                    });
                }
                Ok(self)
            }
            Self::Hinge {
                anchor_a,
                anchor_b,
                axis_a,
                axis_b,
            } => {
                anchor_a.validate("anchor_a")?;
                anchor_b.validate("anchor_b")?;
                axis_a.validate("axis_a")?;
                axis_b.validate("axis_b")?;
                let Some(ua) = axis_a.try_normalize() else {
                    return Err(PhysicsError::InvalidParameter {
                        field: "axis_a",
                        message: "hinge axis_a must be non-zero".to_owned(),
                    });
                };
                let Some(ub) = axis_b.try_normalize() else {
                    return Err(PhysicsError::InvalidParameter {
                        field: "axis_b",
                        message: "hinge axis_b must be non-zero".to_owned(),
                    });
                };
                Ok(Self::Hinge {
                    anchor_a,
                    anchor_b,
                    axis_a: ua,
                    axis_b: ub,
                })
            }
        }
    }
}

/// Stored constraint binding two body handles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Constraint {
    /// First body handle.
    pub body_a: BodyId,
    /// Second body handle.
    pub body_b: BodyId,
    /// Constraint specification.
    pub kind: ConstraintKind,
}

/// Applies spring impulses once per fixed step, then runs positional/velocity constraint
/// iterations for `Distance`, `Fixed`, and `Hinge` joints.
pub fn solve_constraints(
    bodies: &mut [RigidBody],
    entries: &[(usize, usize, ConstraintKind)],
    iterations: u32,
    dt: f64,
) {
    // 1. Apply damped Hooke's-law spring impulses once per step.
    for &(idx_a, idx_b, kind) in entries {
        if idx_a == idx_b {
            continue;
        }
        if let ConstraintKind::Spring {
            anchor_a,
            anchor_b,
            rest_length,
            stiffness,
            damping,
        } = kind
        {
            let (Some(a), Some(b)) = (bodies.get(idx_a), bodies.get(idx_b)) else {
                continue;
            };
            let inv_ma = effective_inv_mass(a);
            let inv_mb = effective_inv_mass(b);
            if inv_ma + inv_mb <= EPSILON {
                continue;
            }
            let pa = a.transform().transform_point(anchor_a);
            let pb = b.transform().transform_point(anchor_b);
            let delta = pb - pa;
            let dist = delta.length();
            if dist <= EPSILON {
                continue;
            }
            let n = delta / dist;
            let stretch = dist - rest_length;
            let rel_v = (b.linear_velocity - a.linear_velocity).dot(n);
            let force_mag = stiffness * stretch + damping * rel_v;
            let impulse = n * (force_mag * dt);
            if impulse.is_finite() {
                if inv_ma > 0.0 {
                    bodies[idx_a].linear_velocity += impulse * inv_ma;
                }
                if inv_mb > 0.0 {
                    bodies[idx_b].linear_velocity -= impulse * inv_mb;
                }
            }
        }
    }

    // 2. Iterative projection for rigid constraints (`Distance`, `Fixed`, `Hinge`).
    let iters = iterations.max(1);
    for _ in 0..iters {
        for &(idx_a, idx_b, kind) in entries {
            if idx_a == idx_b {
                continue;
            }
            let (Some(a), Some(b)) = (bodies.get(idx_a), bodies.get(idx_b)) else {
                continue;
            };
            let inv_ma = effective_inv_mass(a);
            let inv_mb = effective_inv_mass(b);
            let inv_sum = inv_ma + inv_mb;
            if inv_sum <= EPSILON {
                continue;
            }
            match kind {
                ConstraintKind::Spring { .. } => {}
                ConstraintKind::Distance {
                    anchor_a,
                    anchor_b,
                    rest_length,
                } => {
                    let pa = a.transform().transform_point(anchor_a);
                    let pb = b.transform().transform_point(anchor_b);
                    let delta = pb - pa;
                    let dist = delta.length();
                    if dist <= EPSILON {
                        continue;
                    }
                    let n = delta / dist;
                    let corr = n * ((dist - rest_length) / inv_sum);
                    if corr.is_finite() {
                        if inv_ma > 0.0 {
                            bodies[idx_a].position += corr * inv_ma;
                        }
                        if inv_mb > 0.0 {
                            bodies[idx_b].position -= corr * inv_mb;
                        }
                        let rv = bodies[idx_b].linear_velocity - bodies[idx_a].linear_velocity;
                        let impulse = n * (-rv.dot(n) / inv_sum);
                        if impulse.is_finite() {
                            if inv_ma > 0.0 {
                                bodies[idx_a].linear_velocity -= impulse * inv_ma;
                            }
                            if inv_mb > 0.0 {
                                bodies[idx_b].linear_velocity += impulse * inv_mb;
                            }
                        }
                    }
                }
                ConstraintKind::Fixed { local_offset } => {
                    let target_b = a.transform().transform_point(local_offset);
                    let delta = target_b - b.position;
                    let corr = delta / inv_sum;
                    if corr.is_finite() {
                        if inv_ma > 0.0 {
                            bodies[idx_a].position -= corr * inv_ma;
                        }
                        if inv_mb > 0.0 {
                            bodies[idx_b].position += corr * inv_mb;
                        }
                        let rv = bodies[idx_b].linear_velocity - bodies[idx_a].linear_velocity;
                        let j = rv / inv_sum;
                        if j.is_finite() {
                            if inv_ma > 0.0 {
                                bodies[idx_a].linear_velocity += j * inv_ma;
                            }
                            if inv_mb > 0.0 {
                                bodies[idx_b].linear_velocity -= j * inv_mb;
                            }
                        }
                    }
                }
                ConstraintKind::Hinge {
                    anchor_a,
                    anchor_b,
                    axis_a,
                    axis_b,
                } => {
                    // Positional anchor alignment.
                    let pa = a.transform().transform_point(anchor_a);
                    let pb = b.transform().transform_point(anchor_b);
                    let delta = pb - pa;
                    let corr = delta / inv_sum;
                    if corr.is_finite() {
                        if inv_ma > 0.0 {
                            bodies[idx_a].position += corr * inv_ma;
                        }
                        if inv_mb > 0.0 {
                            bodies[idx_b].position -= corr * inv_mb;
                        }
                    }
                    // Angular hinge axis alignment (restricts rotation orthogonal to hinge axis).
                    let wa = bodies[idx_a]
                        .rotation
                        .rotate_vec3(axis_a)
                        .normalize_or(Vec3::Y);
                    let wb = bodies[idx_b]
                        .rotation
                        .rotate_vec3(axis_b)
                        .normalize_or(Vec3::Y);
                    let align_err = wb.cross(wa);
                    if align_err.is_finite() && align_err.length_sq() > EPSILON * EPSILON {
                        let angle = wa.dot(wb).clamp(-1.0, 1.0).acos();
                        let rot_axis = align_err.normalize_or(Vec3::X);
                        if inv_ma > 0.0 && inv_mb > 0.0 {
                            let half = 0.5 * angle;
                            if let Ok(q_fix) = Quat::from_axis_angle(rot_axis, half) {
                                bodies[idx_b].rotation = q_fix
                                    .mul_quat(bodies[idx_b].rotation)
                                    .normalize_or_identity();
                            }
                            if let Ok(q_fix_a) = Quat::from_axis_angle(-rot_axis, half) {
                                bodies[idx_a].rotation = q_fix_a
                                    .mul_quat(bodies[idx_a].rotation)
                                    .normalize_or_identity();
                            }
                        } else if inv_mb > 0.0 {
                            if let Ok(q_fix) = Quat::from_axis_angle(rot_axis, angle) {
                                bodies[idx_b].rotation = q_fix
                                    .mul_quat(bodies[idx_b].rotation)
                                    .normalize_or_identity();
                            }
                        } else if inv_ma > 0.0 {
                            if let Ok(q_fix) = Quat::from_axis_angle(-rot_axis, angle) {
                                bodies[idx_a].rotation = q_fix
                                    .mul_quat(bodies[idx_a].rotation)
                                    .normalize_or_identity();
                            }
                        }
                        // Remove relative angular velocity perpendicular to hinge axis.
                        let rel_w = bodies[idx_b].angular_velocity - bodies[idx_a].angular_velocity;
                        let perp_w = rel_w - wa * rel_w.dot(wa);
                        let w_fix = perp_w / inv_sum;
                        if w_fix.is_finite() {
                            if inv_ma > 0.0 {
                                bodies[idx_a].angular_velocity += w_fix * inv_ma;
                            }
                            if inv_mb > 0.0 {
                                bodies[idx_b].angular_velocity -= w_fix * inv_mb;
                            }
                        }
                    }
                }
            }
        }
    }
}

#[inline]
fn effective_inv_mass(b: &RigidBody) -> f64 {
    if b.kind == BodyKind::Dynamic {
        b.inv_mass
    } else {
        0.0
    }
}

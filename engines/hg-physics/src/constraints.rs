//! Basic physical constraints (`Distance` and `Fixed`) resolved sequentially.

use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use crate::body::{BodyId, BodyKind, PhysicsWorldId, RigidBody};
use crate::error::{PhysicsError, PhysicsResult};
use crate::math::{validate_finite, Vec3, EPSILON};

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

/// Supported Phase 5 constraint types.
///
/// Hinge and spring joints are intentionally deferred until multi-body island solving is added.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ConstraintKind {
    /// Maintains a target distance `rest_length >= 0` between two world bodies (anchor at local offsets).
    Distance {
        /// Local anchor on body A.
        anchor_a: Vec3,
        /// Local anchor on body B.
        anchor_b: Vec3,
        /// Target separation distance in meters (`>= 0.0`).
        rest_length: f64,
    },
    /// Locks body B relative to body A at a constant local offset (`anchor_a - anchor_b`).
    Fixed {
        /// Desired local position offset from A to B in A's local frame.
        local_offset: Vec3,
    },
}

impl ConstraintKind {
    /// Validates finite values and non-negative rest lengths.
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

/// Applies one pass of positional and velocity stabilization for active constraints.
pub fn solve_constraints(
    bodies: &mut [RigidBody],
    entries: &[(usize, usize, ConstraintKind)],
    iterations: u32,
) {
    let iters = iterations.max(1);
    for _ in 0..iters {
        for &(idx_a, idx_b, kind) in entries {
            if idx_a == idx_b {
                continue;
            }
            let (Some(a), Some(b)) = (bodies.get(idx_a), bodies.get(idx_b)) else {
                continue;
            };
            let inv_ma = if a.kind == BodyKind::Dynamic {
                a.inv_mass
            } else {
                0.0
            };
            let inv_mb = if b.kind == BodyKind::Dynamic {
                b.inv_mass
            } else {
                0.0
            };
            let inv_sum = inv_ma + inv_mb;
            if inv_sum <= EPSILON {
                continue;
            }
            match kind {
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
                    let error = dist - rest_length;
                    let corr = n * (error / inv_sum);
                    if corr.is_finite() {
                        if inv_ma > 0.0 {
                            bodies[idx_a].position += corr * inv_ma;
                        }
                        if inv_mb > 0.0 {
                            bodies[idx_b].position -= corr * inv_mb;
                        }
                        let rv = bodies[idx_b].linear_velocity - bodies[idx_a].linear_velocity;
                        let vn = rv.dot(n);
                        let impulse = n * (-vn / inv_sum);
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
            }
        }
    }
}

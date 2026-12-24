//! Sequential impulse rigid-body contact solver with restitution, Coulomb friction,
//! angular impulses, and slop-based positional correction.

use crate::body::{BodyKind, PhysicsMaterial, RigidBody};
use crate::math::{Vec3, EPSILON};
use crate::narrowphase::ContactManifold;

/// Tunable parameters for the contact solver.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SolverConfig {
    /// Number of sequential impulse velocity iterations per fixed step.
    pub velocity_iterations: u32,
    /// Penetration allowance before positional correction activates (meters).
    pub penetration_slop: f64,
    /// Fraction of excess penetration corrected per step (`0.0..=1.0`).
    pub correction_percent: f64,
    /// Minimum closing speed (`m/s`) required before restitution bounce activates.
    pub restitution_velocity_threshold: f64,
    /// Maximum position correction distance per contact per step (`m`) to avoid explosions.
    pub max_correction_per_contact: f64,
}

impl Default for SolverConfig {
    fn default() -> Self {
        Self {
            velocity_iterations: 8,
            penetration_slop: 0.005,
            correction_percent: 0.45,
            restitution_velocity_threshold: 0.5,
            max_correction_per_contact: 0.25,
        }
    }
}

/// Resolved contact binding used during sequential impulse iterations.
pub struct SolverContact<'a> {
    /// Body slot index A.
    pub body_a: usize,
    /// Body slot index B.
    pub body_b: usize,
    /// Combined surface material.
    pub material: PhysicsMaterial,
    /// Narrow-phase manifold (`normal` points **A → B**).
    pub manifold: &'a ContactManifold,
}

/// Resolves contact velocities via sequential impulses and applies positional correction.
///
/// Guarantees:
/// - Skips sensor contacts and static/kinematic-vs-static/kinematic pairs.
/// - Clamps impulse magnitudes against negative normal impulse accumulation (no sticky adhesion).
/// - Suppresses bounce below `restitution_velocity_threshold` so resting bodies stabilize.
/// - Guards against non-finite intermediate values to prevent NaN/Inf propagation.
pub fn solve_contacts(
    bodies: &mut [RigidBody],
    contacts: &[SolverContact<'_>],
    cfg: &SolverConfig,
) {
    let iters = cfg.velocity_iterations.max(1);
    for _ in 0..iters {
        for c in contacts {
            if c.manifold.is_sensor || c.body_a == c.body_b {
                continue;
            }
            let (Some(a_val), Some(b_val)) = (bodies.get(c.body_a), bodies.get(c.body_b)) else {
                continue;
            };
            let inv_ma = effective_inv_mass(a_val);
            let inv_mb = effective_inv_mass(b_val);
            if inv_ma + inv_mb <= EPSILON {
                continue;
            }
            let inv_ia = a_val.inv_inertia_world();
            let inv_ib = b_val.inv_inertia_world();

            let n = c.manifold.normal;
            let ra = c.manifold.point.position - a_val.position;
            let rb = c.manifold.point.position - b_val.position;

            let va = a_val.linear_velocity + a_val.angular_velocity.cross(ra);
            let vb = b_val.linear_velocity + b_val.angular_velocity.cross(rb);
            let rv = vb - va;
            let vel_along_normal = rv.dot(n);
            if vel_along_normal > 0.0 {
                continue;
            }

            let ra_cross_n = ra.cross(n);
            let rb_cross_n = rb.cross(n);
            let denom = inv_ma
                + inv_mb
                + n.dot(inv_ia.mul_vec3(ra_cross_n).cross(ra))
                + n.dot(inv_ib.mul_vec3(rb_cross_n).cross(rb));
            if !denom.is_finite() || denom <= EPSILON {
                continue;
            }

            let e = if -vel_along_normal > cfg.restitution_velocity_threshold {
                c.material.restitution
            } else {
                0.0
            };
            let j = (-(1.0 + e) * vel_along_normal / denom).max(0.0);
            if !j.is_finite() {
                continue;
            }
            let impulse = n * j;

            apply_pair_impulse(bodies, c.body_a, c.body_b, ra, rb, impulse);

            // Coulomb tangent friction impulse.
            let (Some(a_after), Some(b_after)) = (bodies.get(c.body_a), bodies.get(c.body_b))
            else {
                continue;
            };
            let va2 = a_after.linear_velocity + a_after.angular_velocity.cross(ra);
            let vb2 = b_after.linear_velocity + b_after.angular_velocity.cross(rb);
            let rv2 = vb2 - va2;
            let tangent_raw = rv2 - n * rv2.dot(n);
            let Some(t) = tangent_raw.try_normalize() else {
                continue;
            };
            let ra_cross_t = ra.cross(t);
            let rb_cross_t = rb.cross(t);
            let t_denom = inv_ma
                + inv_mb
                + t.dot(inv_ia.mul_vec3(ra_cross_t).cross(ra))
                + t.dot(inv_ib.mul_vec3(rb_cross_t).cross(rb));
            if !t_denom.is_finite() || t_denom <= EPSILON {
                continue;
            }
            let jt_unclamped = -rv2.dot(t) / t_denom;
            let max_friction = c.material.friction * j;
            let jt = jt_unclamped.clamp(-max_friction, max_friction);
            if jt.is_finite() {
                apply_pair_impulse(bodies, c.body_a, c.body_b, ra, rb, t * jt);
            }
        }
    }

    // Slop-based positional correction to eliminate residual overlap without adding energy.
    for c in contacts {
        if c.manifold.is_sensor || c.body_a == c.body_b {
            continue;
        }
        let excess = (c.manifold.point.penetration - cfg.penetration_slop).max(0.0);
        if excess <= 0.0 {
            continue;
        }
        let (Some(a_val), Some(b_val)) = (bodies.get(c.body_a), bodies.get(c.body_b)) else {
            continue;
        };
        let inv_ma = effective_inv_mass(a_val);
        let inv_mb = effective_inv_mass(b_val);
        let sum = inv_ma + inv_mb;
        if sum <= EPSILON {
            continue;
        }
        let mag = ((excess / sum) * cfg.correction_percent)
            .min(cfg.max_correction_per_contact / sum.max(EPSILON));
        if !mag.is_finite() {
            continue;
        }
        let corr = c.manifold.normal * mag;
        if inv_ma > 0.0 {
            bodies[c.body_a].position -= corr * inv_ma;
        }
        if inv_mb > 0.0 {
            bodies[c.body_b].position += corr * inv_mb;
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

fn apply_pair_impulse(
    bodies: &mut [RigidBody],
    idx_a: usize,
    idx_b: usize,
    ra: Vec3,
    rb: Vec3,
    impulse: Vec3,
) {
    let inv_ma = effective_inv_mass(&bodies[idx_a]);
    if inv_ma > 0.0 {
        let a = &mut bodies[idx_a];
        let inv_ia = a.inv_inertia_world();
        a.linear_velocity -= impulse * inv_ma;
        a.angular_velocity -= inv_ia.mul_vec3(ra.cross(impulse));
    }
    let inv_mb = effective_inv_mass(&bodies[idx_b]);
    if inv_mb > 0.0 {
        let b = &mut bodies[idx_b];
        let inv_ib = b.inv_inertia_world();
        b.linear_velocity += impulse * inv_mb;
        b.angular_velocity += inv_ib.mul_vec3(rb.cross(impulse));
    }
}

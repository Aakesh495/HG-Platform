//! Sequential impulse rigid-body contact solver with multi-point manifolds,
//! impulse warm-starting, restitution threshold, Coulomb friction, and positional correction.

use std::collections::HashMap;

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
    /// Maximum position correction distance per contact per step (`m`).
    pub max_correction_per_contact: f64,
    /// Enables impulse warm-starting across consecutive fixed steps (`0.0` disables).
    pub warm_start_factor: f64,
}

impl Default for SolverConfig {
    fn default() -> Self {
        Self {
            velocity_iterations: 8,
            penetration_slop: 0.005,
            correction_percent: 0.45,
            restitution_velocity_threshold: 0.5,
            max_correction_per_contact: 0.25,
            warm_start_factor: 0.85,
        }
    }
}

/// Key identifying a persistent contact slot across consecutive fixed steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WarmStartKey {
    /// Lower collider slot index.
    pub collider_a: usize,
    /// Higher collider slot index.
    pub collider_b: usize,
    /// Contact point index within the manifold (`0..4`).
    pub point_idx: u8,
}

/// Cached accumulated impulse applied during warm-starting.
#[derive(Debug, Clone, Copy, Default)]
pub struct CachedImpulse {
    /// Accumulated normal impulse magnitude (`>= 0.0`).
    pub normal_impulse: f64,
    /// Accumulated tangent impulse magnitude.
    pub tangent_impulse: f64,
    /// Last contact tangent direction.
    pub tangent_dir: Vec3,
}

/// Bounded persistent impulse cache used by [`solve_contacts`].
#[derive(Debug, Default)]
pub struct WarmStartCache {
    prev: HashMap<WarmStartKey, CachedImpulse>,
    next: HashMap<WarmStartKey, CachedImpulse>,
}

impl WarmStartCache {
    /// Creates an empty warm-start cache.
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears all cached impulses (call on world reset/shutdown).
    pub fn clear(&mut self) {
        self.prev.clear();
        self.next.clear();
    }

    /// Rotates `next` into `prev` after a simulation step completes.
    pub fn advance(&mut self) {
        std::mem::swap(&mut self.prev, &mut self.next);
        self.next.clear();
    }

    /// Estimated heap bytes held by the warm-start maps.
    pub fn estimated_bytes(&self) -> u64 {
        let entry = std::mem::size_of::<(WarmStartKey, CachedImpulse)>();
        ((self.prev.capacity() + self.next.capacity()) * entry) as u64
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
    /// Narrow-phase multi-point manifold (`normal` points **A → B**).
    pub manifold: &'a ContactManifold,
}

/// Resolves multi-point contact manifolds with warm-starting, Coulomb friction,
/// restitution thresholding, and slop-based positional correction.
pub fn solve_contacts(
    bodies: &mut [RigidBody],
    contacts: &[SolverContact<'_>],
    cfg: &SolverConfig,
    warm_cache: &mut WarmStartCache,
) {
    // Expand contact points with accumulated normal/tangent state and capture restitution bias
    // once from the pre-solve closing velocity (classic Erin Catto sequential-impulse rule so
    // later iterations never undo an elastic bounce).
    let mut point_states: Vec<CachedImpulse> = Vec::with_capacity(contacts.len() * 2);
    let mut rest_bias: Vec<f64> = Vec::with_capacity(contacts.len() * 2);
    let mut offsets: Vec<usize> = Vec::with_capacity(contacts.len());
    for c in contacts {
        offsets.push(point_states.len());
        if c.manifold.is_sensor || c.body_a == c.body_b {
            continue;
        }
        let n = c.manifold.normal;
        for (p_idx, pt) in c.manifold.active_points().iter().enumerate() {
            let a0 = &bodies[c.body_a];
            let b0 = &bodies[c.body_b];
            let ra0 = pt.position - a0.position;
            let rb0 = pt.position - b0.position;
            let vn0 = ((b0.linear_velocity + b0.angular_velocity.cross(rb0))
                - (a0.linear_velocity + a0.angular_velocity.cross(ra0)))
            .dot(n);
            let bias = if -vn0 > cfg.restitution_velocity_threshold {
                -c.material.restitution * vn0
            } else {
                0.0
            };

            let key = WarmStartKey {
                collider_a: c.manifold.collider_a,
                collider_b: c.manifold.collider_b,
                point_idx: p_idx as u8,
            };
            let mut st = CachedImpulse::default();
            if cfg.warm_start_factor > 0.0 && bias == 0.0 {
                if let Some(&prev) = warm_cache.prev.get(&key) {
                    st.normal_impulse = (prev.normal_impulse * cfg.warm_start_factor).max(0.0);
                    st.tangent_impulse = prev.tangent_impulse * cfg.warm_start_factor;
                    st.tangent_dir = prev.tangent_dir;
                    if st.normal_impulse.is_finite() && st.normal_impulse > 0.0 {
                        let impulse = n * st.normal_impulse + st.tangent_dir * st.tangent_impulse;
                        if impulse.is_finite() {
                            apply_pair_impulse(bodies, c.body_a, c.body_b, ra0, rb0, impulse);
                        }
                    }
                }
            }
            point_states.push(st);
            rest_bias.push(bias);
        }
    }

    let iters = cfg.velocity_iterations.max(1);
    for _ in 0..iters {
        for (ci, c) in contacts.iter().enumerate() {
            if c.manifold.is_sensor || c.body_a == c.body_b {
                continue;
            }
            let base_offset = offsets[ci];
            let inv_ma = effective_inv_mass(&bodies[c.body_a]);
            let inv_mb = effective_inv_mass(&bodies[c.body_b]);
            if inv_ma + inv_mb <= EPSILON {
                continue;
            }
            let n = c.manifold.normal;

            for (p_idx, pt) in c.manifold.active_points().iter().enumerate() {
                let st_idx = base_offset + p_idx;
                let a_val = &bodies[c.body_a];
                let b_val = &bodies[c.body_b];
                let inv_ia = a_val.inv_inertia_world();
                let inv_ib = b_val.inv_inertia_world();
                let ra = pt.position - a_val.position;
                let rb = pt.position - b_val.position;

                let va = a_val.linear_velocity + a_val.angular_velocity.cross(ra);
                let vb = b_val.linear_velocity + b_val.angular_velocity.cross(rb);
                let rv = vb - va;
                let vel_along_normal = rv.dot(n);

                let ra_cross_n = ra.cross(n);
                let rb_cross_n = rb.cross(n);
                let denom = inv_ma
                    + inv_mb
                    + n.dot(inv_ia.mul_vec3(ra_cross_n).cross(ra))
                    + n.dot(inv_ib.mul_vec3(rb_cross_n).cross(rb));
                if !denom.is_finite() || denom <= EPSILON {
                    continue;
                }

                let target_vn = rest_bias[st_idx];
                let dj = -(vel_along_normal - target_vn) / denom;
                let old_jn = point_states[st_idx].normal_impulse;
                let new_jn = (old_jn + dj).max(0.0);
                let applied_jn = new_jn - old_jn;
                point_states[st_idx].normal_impulse = new_jn;

                if applied_jn.is_finite() && applied_jn.abs() > 0.0 {
                    apply_pair_impulse(bodies, c.body_a, c.body_b, ra, rb, n * applied_jn);
                }

                // Coulomb tangent friction clamped to accumulated normal impulse.
                let a_after = &bodies[c.body_a];
                let b_after = &bodies[c.body_b];
                let va2 = a_after.linear_velocity + a_after.angular_velocity.cross(ra);
                let vb2 = b_after.linear_velocity + b_after.angular_velocity.cross(rb);
                let rv2 = vb2 - va2;
                let tangent_raw = rv2 - n * rv2.dot(n);
                if let Some(t) = tangent_raw.try_normalize() {
                    let ra_cross_t = ra.cross(t);
                    let rb_cross_t = rb.cross(t);
                    let t_denom = inv_ma
                        + inv_mb
                        + t.dot(inv_ia.mul_vec3(ra_cross_t).cross(ra))
                        + t.dot(inv_ib.mul_vec3(rb_cross_t).cross(rb));
                    if t_denom.is_finite() && t_denom > EPSILON {
                        let djt = -rv2.dot(t) / t_denom;
                        let max_f = c.material.friction * new_jn;
                        let old_jt = point_states[st_idx].tangent_impulse;
                        let new_jt = (old_jt + djt).clamp(-max_f, max_f);
                        let applied_jt = new_jt - old_jt;
                        point_states[st_idx].tangent_impulse = new_jt;
                        point_states[st_idx].tangent_dir = t;
                        if applied_jt.is_finite() && applied_jt.abs() > 0.0 {
                            apply_pair_impulse(bodies, c.body_a, c.body_b, ra, rb, t * applied_jt);
                        }
                    }
                }
            }
        }
    }

    // Store warm-start cache for next fixed step.
    warm_cache.next.clear();
    if cfg.warm_start_factor > 0.0 {
        for (ci, c) in contacts.iter().enumerate() {
            if c.manifold.is_sensor || c.body_a == c.body_b {
                continue;
            }
            let base_offset = offsets[ci];
            for p_idx in 0..c.manifold.point_count {
                let key = WarmStartKey {
                    collider_a: c.manifold.collider_a,
                    collider_b: c.manifold.collider_b,
                    point_idx: p_idx as u8,
                };
                warm_cache
                    .next
                    .insert(key, point_states[base_offset + p_idx]);
            }
        }
    }
    warm_cache.advance();

    // Slop-based positional correction using the deepest contact point per manifold.
    for c in contacts {
        if c.manifold.is_sensor || c.body_a == c.body_b {
            continue;
        }
        let deepest = c.manifold.deepest_point();
        let excess = (deepest.penetration - cfg.penetration_slop).max(0.0);
        if excess <= 0.0 {
            continue;
        }
        let inv_ma = effective_inv_mass(&bodies[c.body_a]);
        let inv_mb = effective_inv_mass(&bodies[c.body_b]);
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

//! Primary HG Physics World managing lifecycle, bodies, colliders, constraints,
//! fixed-timestep simulation, spatial queries, and diagnostics.

use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::body::{
    BodyId, BodyKind, PhysicsMaterial, PhysicsWorldId, RigidBody, RigidBodyDescriptor,
};
use crate::broadphase::{BroadPhaseEntry, BroadPhaseSap};
use crate::bvh::{Bvh, BvhItem};
use crate::constraints::{solve_constraints, Constraint, ConstraintId, ConstraintKind};
use crate::diagnostics::{PhysicsDiagnosticsSnapshot, PhysicsWorldState};
use crate::error::{PhysicsError, PhysicsResult};
use crate::math::{validate_finite, PhysicsTransform, Vec3, EPSILON};
use crate::narrowphase::{collide_shapes, collide_shapes_manifold, ContactManifold};
use crate::query::{
    distance_point_to_shape, raycast_shape_unchecked, DistanceHit, OverlapHit, QueryFilter, Ray,
    RaycastHit,
};
use crate::shape::{Aabb3, Collider, ColliderDescriptor, ColliderId, Shape};
use crate::solver::{solve_contacts, SolverConfig, SolverContact, WarmStartCache};

/// Default maximum rigid bodies per physics world.
pub const DEFAULT_MAX_BODIES: usize = 65_536;
/// Default maximum colliders per physics world.
pub const DEFAULT_MAX_COLLIDERS: usize = 131_072;
/// Default maximum constraints per physics world.
pub const DEFAULT_MAX_CONSTRAINTS: usize = 32_768;
/// Default Earth gravitational acceleration (`m/s^2`, right-handed Y-up).
pub const DEFAULT_GRAVITY: Vec3 = Vec3::new(0.0, -9.81, 0.0);

/// Validated configuration for a [`PhysicsWorld`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhysicsConfig {
    /// Global gravity vector (`m/s^2`).
    pub gravity: Vec3,
    /// Fixed simulation timestep in seconds (`> 0.0`, default `1/60`).
    pub fixed_dt_secs: f64,
    /// Maximum catch-up substeps allowed when stepping an arbitrary frame `dt` (`1..=32`).
    pub max_substeps: u32,
    /// Sequential impulse solver velocity iterations (`1..=64`).
    pub solver_iterations: u32,
    /// Constraint solver iterations (`1..=64`).
    pub constraint_iterations: u32,
    /// Linear speed threshold (`m/s`) below which bodies accumulate sleep time.
    pub sleep_linear_threshold: f64,
    /// Angular speed threshold (`rad/s`) below which bodies accumulate sleep time.
    pub sleep_angular_threshold: f64,
    /// Continuous duration (`s`) below thresholds required to sleep.
    pub sleep_time_threshold: f64,
    /// Maximum rigid bodies allowed in this world.
    pub max_bodies: usize,
    /// Maximum colliders allowed in this world.
    pub max_colliders: usize,
    /// Maximum constraints allowed in this world.
    pub max_constraints: usize,
}

impl Default for PhysicsConfig {
    fn default() -> Self {
        Self {
            gravity: DEFAULT_GRAVITY,
            fixed_dt_secs: 1.0 / 60.0,
            max_substeps: 5,
            solver_iterations: 8,
            constraint_iterations: 4,
            sleep_linear_threshold: 0.05,
            sleep_angular_threshold: 0.08,
            sleep_time_threshold: 0.5,
            max_bodies: DEFAULT_MAX_BODIES,
            max_colliders: DEFAULT_MAX_COLLIDERS,
            max_constraints: DEFAULT_MAX_CONSTRAINTS,
        }
    }
}

impl PhysicsConfig {
    /// Validates all configuration parameters.
    pub fn validate(self) -> PhysicsResult<Self> {
        self.gravity.validate("gravity")?;
        validate_finite(self.fixed_dt_secs, "fixed_dt_secs")?;
        validate_finite(self.sleep_linear_threshold, "sleep_linear_threshold")?;
        validate_finite(self.sleep_angular_threshold, "sleep_angular_threshold")?;
        validate_finite(self.sleep_time_threshold, "sleep_time_threshold")?;
        if self.fixed_dt_secs <= EPSILON {
            return Err(PhysicsError::InvalidParameter {
                field: "fixed_dt_secs",
                message: "fixed_dt_secs must be > 0".to_owned(),
            });
        }
        if !(1..=32).contains(&self.max_substeps) {
            return Err(PhysicsError::InvalidParameter {
                field: "max_substeps",
                message: format!("max_substeps must be in 1..=32, got {}", self.max_substeps),
            });
        }
        if !(1..=64).contains(&self.solver_iterations) {
            return Err(PhysicsError::InvalidParameter {
                field: "solver_iterations",
                message: "solver_iterations must be in 1..=64".to_owned(),
            });
        }
        if !(1..=64).contains(&self.constraint_iterations) {
            return Err(PhysicsError::InvalidParameter {
                field: "constraint_iterations",
                message: "constraint_iterations must be in 1..=64".to_owned(),
            });
        }
        if self.max_bodies == 0 || self.max_bodies > u32::MAX as usize {
            return Err(PhysicsError::InvalidParameter {
                field: "max_bodies",
                message: "max_bodies must be in 1..=u32::MAX".to_owned(),
            });
        }
        if self.max_colliders == 0 || self.max_colliders > u32::MAX as usize {
            return Err(PhysicsError::InvalidParameter {
                field: "max_colliders",
                message: "max_colliders must be in 1..=u32::MAX".to_owned(),
            });
        }
        if self.max_constraints == 0 || self.max_constraints > u32::MAX as usize {
            return Err(PhysicsError::InvalidParameter {
                field: "max_constraints",
                message: "max_constraints must be in 1..=u32::MAX".to_owned(),
            });
        }
        if self.sleep_linear_threshold < 0.0
            || self.sleep_angular_threshold < 0.0
            || self.sleep_time_threshold < 0.0
        {
            return Err(PhysicsError::InvalidParameter {
                field: "sleep_thresholds",
                message: "sleep thresholds must be >= 0.0".to_owned(),
            });
        }
        Ok(self)
    }
}

struct Slot<T> {
    generation: NonZeroU32,
    retired: bool,
    value: Option<T>,
}

/// Complete deterministic rigid-body simulation world.
pub struct PhysicsWorld {
    world_id: PhysicsWorldId,
    config: PhysicsConfig,
    solver_config: SolverConfig,
    state: PhysicsWorldState,
    accumulator_secs: f64,
    step_count: u64,

    body_slots: Vec<Slot<RigidBody>>,
    body_free: VecDeque<u32>,
    body_count: usize,

    collider_slots: Vec<Slot<Collider>>,
    collider_free: VecDeque<u32>,
    collider_count: usize,

    constraint_slots: Vec<Slot<Constraint>>,
    constraint_free: VecDeque<u32>,
    constraint_count: usize,

    // Reusable per-step scratch buffers & acceleration structures.
    broadphase: BroadPhaseSap,
    query_bvh: Bvh,
    bvh_items_scratch: Vec<BvhItem>,
    bvh_planes_scratch: Vec<usize>,
    bvh_dirty: bool,
    warm_cache: WarmStartCache,
    finite_entries: Vec<BroadPhaseEntry>,
    plane_entries: Vec<(usize, usize)>,
    candidate_pairs: Vec<(usize, usize)>,
    manifolds: Vec<ContactManifold>,
    sensor_overlaps: Vec<(ColliderId, ColliderId)>,
    dense_bodies_scratch: Vec<RigidBody>,
    body_slot_to_dense: Vec<Option<usize>>,

    // Timing metrics (microseconds).
    last_step_us: u64,
    last_broadphase_us: u64,
    last_narrowphase_us: u64,
    last_solver_us: u64,
    last_query_us: u64,
    last_pair_count: usize,
    last_contact_count: usize,
}

impl PhysicsWorld {
    /// Creates a new [`PhysicsWorld`] with a unique ID and default configuration.
    pub fn new() -> Self {
        Self::with_config(PhysicsWorldId::next(), PhysicsConfig::default())
            .expect("default physics config is valid")
    }

    /// Creates a new [`PhysicsWorld`] with an explicit ID and validated config.
    pub fn with_config(world_id: PhysicsWorldId, config: PhysicsConfig) -> PhysicsResult<Self> {
        let cfg = config.validate()?;
        let solver_config = SolverConfig {
            velocity_iterations: cfg.solver_iterations,
            ..SolverConfig::default()
        };
        Ok(Self {
            world_id,
            config: cfg,
            solver_config,
            state: PhysicsWorldState::Created,
            accumulator_secs: 0.0,
            step_count: 0,
            body_slots: Vec::new(),
            body_free: VecDeque::new(),
            body_count: 0,
            collider_slots: Vec::new(),
            collider_free: VecDeque::new(),
            collider_count: 0,
            constraint_slots: Vec::new(),
            constraint_free: VecDeque::new(),
            constraint_count: 0,
            broadphase: BroadPhaseSap::new(),
            query_bvh: Bvh::new(),
            bvh_items_scratch: Vec::new(),
            bvh_planes_scratch: Vec::new(),
            bvh_dirty: true,
            warm_cache: WarmStartCache::new(),
            finite_entries: Vec::new(),
            plane_entries: Vec::new(),
            candidate_pairs: Vec::new(),
            manifolds: Vec::new(),
            sensor_overlaps: Vec::new(),
            dense_bodies_scratch: Vec::new(),
            body_slot_to_dense: Vec::new(),
            last_step_us: 0,
            last_broadphase_us: 0,
            last_narrowphase_us: 0,
            last_solver_us: 0,
            last_query_us: 0,
            last_pair_count: 0,
            last_contact_count: 0,
        })
    }

    /// Returns this world's unique identifier.
    pub const fn world_id(&self) -> PhysicsWorldId {
        self.world_id
    }

    /// Returns the active [`PhysicsConfig`].
    pub const fn config(&self) -> &PhysicsConfig {
        &self.config
    }

    /// Updates runtime configuration (validates parameters; rejects when shut down).
    pub fn configure(&mut self, config: PhysicsConfig) -> PhysicsResult<()> {
        self.ensure_not_shutdown()?;
        let cfg = config.validate()?;
        self.config = cfg;
        self.solver_config.velocity_iterations = cfg.solver_iterations;
        Ok(())
    }

    /// Returns the current lifecycle state.
    pub const fn state(&self) -> PhysicsWorldState {
        self.state
    }

    /// Initializes the physics world (`Created` → `Initialized`).
    pub fn initialize(&mut self) -> PhysicsResult<()> {
        match self.state {
            PhysicsWorldState::Created => {
                self.state = PhysicsWorldState::Initialized;
                Ok(())
            }
            PhysicsWorldState::Initialized | PhysicsWorldState::Running => Ok(()),
            PhysicsWorldState::Paused => Err(PhysicsError::InvalidLifecycleState {
                world_id: self.world_id,
                state: "paused",
            }),
            PhysicsWorldState::ShutDown => Err(PhysicsError::InvalidLifecycleState {
                world_id: self.world_id,
                state: "shut_down",
            }),
        }
    }

    /// Starts simulation (`Initialized` / `Created` → `Running`).
    pub fn start(&mut self) -> PhysicsResult<()> {
        match self.state {
            PhysicsWorldState::Created | PhysicsWorldState::Initialized => {
                self.state = PhysicsWorldState::Running;
                Ok(())
            }
            PhysicsWorldState::Running => Ok(()),
            PhysicsWorldState::Paused => {
                self.state = PhysicsWorldState::Running;
                Ok(())
            }
            PhysicsWorldState::ShutDown => Err(PhysicsError::InvalidLifecycleState {
                world_id: self.world_id,
                state: "shut_down",
            }),
        }
    }

    /// Pauses simulation without losing bodies or accumulator state.
    pub fn pause(&mut self) -> PhysicsResult<()> {
        match self.state {
            PhysicsWorldState::Running => {
                self.state = PhysicsWorldState::Paused;
                self.accumulator_secs = 0.0;
                Ok(())
            }
            PhysicsWorldState::Paused => Ok(()),
            PhysicsWorldState::ShutDown => Err(PhysicsError::InvalidLifecycleState {
                world_id: self.world_id,
                state: "shut_down",
            }),
            PhysicsWorldState::Created | PhysicsWorldState::Initialized => Ok(()),
        }
    }

    /// Resumes simulation from `Paused` → `Running`.
    pub fn resume(&mut self) -> PhysicsResult<()> {
        match self.state {
            PhysicsWorldState::Paused => {
                self.accumulator_secs = 0.0;
                self.state = PhysicsWorldState::Running;
                Ok(())
            }
            PhysicsWorldState::Running => Ok(()),
            PhysicsWorldState::ShutDown => Err(PhysicsError::InvalidLifecycleState {
                world_id: self.world_id,
                state: "shut_down",
            }),
            _ => Err(PhysicsError::InvalidLifecycleState {
                world_id: self.world_id,
                state: "not_started",
            }),
        }
    }

    /// Clears all bodies, colliders, constraints, and simulation counters while keeping the world usable.
    pub fn reset(&mut self) -> PhysicsResult<()> {
        self.ensure_not_shutdown()?;
        self.clear_contents();
        self.accumulator_secs = 0.0;
        self.step_count = 0;
        self.last_step_us = 0;
        self.last_broadphase_us = 0;
        self.last_narrowphase_us = 0;
        self.last_solver_us = 0;
        self.last_query_us = 0;
        self.last_pair_count = 0;
        self.last_contact_count = 0;
        if self.state == PhysicsWorldState::Running || self.state == PhysicsWorldState::Paused {
            self.state = PhysicsWorldState::Initialized;
        }
        Ok(())
    }

    /// Shuts down the physics world, releasing all bodies, colliders, and constraints.
    pub fn shutdown(&mut self) {
        self.clear_contents();
        self.state = PhysicsWorldState::ShutDown;
    }

    fn clear_contents(&mut self) {
        self.body_slots.clear();
        self.body_free.clear();
        self.body_count = 0;
        self.collider_slots.clear();
        self.collider_free.clear();
        self.collider_count = 0;
        self.constraint_slots.clear();
        self.constraint_free.clear();
        self.constraint_count = 0;
        self.finite_entries.clear();
        self.plane_entries.clear();
        self.candidate_pairs.clear();
        self.manifolds.clear();
        self.sensor_overlaps.clear();
        self.dense_bodies_scratch.clear();
        self.body_slot_to_dense.clear();
        self.warm_cache.clear();
        self.bvh_items_scratch.clear();
        self.bvh_planes_scratch.clear();
        self.bvh_dirty = true;
    }

    fn ensure_not_shutdown(&self) -> PhysicsResult<()> {
        if self.state == PhysicsWorldState::ShutDown {
            return Err(PhysicsError::InvalidLifecycleState {
                world_id: self.world_id,
                state: "shut_down",
            });
        }
        Ok(())
    }

    /// Creates a new rigid body and returns its generational [`BodyId`].
    pub fn add_body(&mut self, desc: RigidBodyDescriptor) -> PhysicsResult<BodyId> {
        self.ensure_not_shutdown()?;
        let body = RigidBody::from_descriptor(desc)?;
        let (idx, gen) = alloc_slot(
            &mut self.body_slots,
            &mut self.body_free,
            self.config.max_bodies,
            "bodies",
            body,
        )?;
        self.body_count += 1;
        self.bvh_dirty = true;
        Ok(BodyId::from_parts(self.world_id, idx, gen))
    }

    /// Removes a rigid body and cascades removal to all attached colliders and constraints.
    pub fn remove_body(&mut self, id: BodyId) -> PhysicsResult<RigidBody> {
        self.ensure_not_shutdown()?;
        self.check_world(id.world_id())?;
        let removed = free_slot(
            &mut self.body_slots,
            &mut self.body_free,
            id.index(),
            id.generation(),
        )
        .ok_or(PhysicsError::StaleBody(id))?;
        self.body_count -= 1;

        // Cascade-remove colliders owned by this body.
        let mut cols_to_remove = Vec::new();
        for (idx, slot) in self.collider_slots.iter().enumerate() {
            if let Some(col) = &slot.value {
                if col.body == id {
                    cols_to_remove.push((idx as u32, slot.generation));
                }
            }
        }
        for (idx, gen) in cols_to_remove {
            if free_slot(&mut self.collider_slots, &mut self.collider_free, idx, gen).is_some() {
                self.collider_count -= 1;
            }
        }

        // Cascade-remove constraints referencing this body.
        let mut cons_to_remove = Vec::new();
        for (idx, slot) in self.constraint_slots.iter().enumerate() {
            if let Some(con) = &slot.value {
                if con.body_a == id || con.body_b == id {
                    cons_to_remove.push((idx as u32, slot.generation));
                }
            }
        }
        for (idx, gen) in cons_to_remove {
            if free_slot(
                &mut self.constraint_slots,
                &mut self.constraint_free,
                idx,
                gen,
            )
            .is_some()
            {
                self.constraint_count -= 1;
            }
        }
        self.bvh_dirty = true;
        Ok(removed)
    }

    /// Returns an immutable reference to a live [`RigidBody`].
    pub fn body(&self, id: BodyId) -> PhysicsResult<&RigidBody> {
        self.ensure_not_shutdown()?;
        self.check_world(id.world_id())?;
        get_slot(&self.body_slots, id.index(), id.generation()).ok_or(PhysicsError::StaleBody(id))
    }

    /// Returns a mutable reference to a live [`RigidBody`].
    pub fn body_mut(&mut self, id: BodyId) -> PhysicsResult<&mut RigidBody> {
        self.ensure_not_shutdown()?;
        self.check_world(id.world_id())?;
        get_slot_mut(&mut self.body_slots, id.index(), id.generation())
            .ok_or(PhysicsError::StaleBody(id))
    }

    /// Sets a body's world position (validates finiteness and wakes dynamic bodies).
    pub fn set_body_position(&mut self, id: BodyId, position: Vec3) -> PhysicsResult<()> {
        position.validate("position")?;
        let b = self.body_mut(id)?;
        b.position = position;
        if b.kind == BodyKind::Dynamic {
            b.wake_up();
        }
        self.bvh_dirty = true;
        Ok(())
    }

    /// Attaches a collider to a live body and returns its [`ColliderId`].
    pub fn add_collider(&mut self, desc: ColliderDescriptor) -> PhysicsResult<ColliderId> {
        self.ensure_not_shutdown()?;
        let d = desc.validate()?;
        let owner = self.body(d.body)?;
        if d.shape.is_plane() && owner.kind != BodyKind::Static {
            return Err(PhysicsError::UnsupportedBodyOperation {
                body: d.body,
                reason: "infinite plane colliders require a Static body",
            });
        }
        let col = Collider {
            body: d.body,
            shape: d.shape,
            local_offset: d.local_offset,
            material: d.material,
            filter: d.filter,
            is_sensor: d.is_sensor,
        };
        let (idx, gen) = alloc_slot(
            &mut self.collider_slots,
            &mut self.collider_free,
            self.config.max_colliders,
            "colliders",
            col,
        )?;
        self.collider_count += 1;
        self.bvh_dirty = true;
        Ok(ColliderId::from_parts(self.world_id, idx, gen))
    }

    /// Removes a collider by handle.
    pub fn remove_collider(&mut self, id: ColliderId) -> PhysicsResult<Collider> {
        self.ensure_not_shutdown()?;
        self.check_world(id.world_id())?;
        let removed = free_slot(
            &mut self.collider_slots,
            &mut self.collider_free,
            id.index(),
            id.generation(),
        )
        .ok_or(PhysicsError::StaleCollider(id))?;
        self.collider_count -= 1;
        self.bvh_dirty = true;
        Ok(removed)
    }

    /// Adds a constraint between two distinct live bodies.
    pub fn add_constraint(
        &mut self,
        body_a: BodyId,
        body_b: BodyId,
        kind: ConstraintKind,
    ) -> PhysicsResult<ConstraintId> {
        self.ensure_not_shutdown()?;
        if body_a == body_b {
            return Err(PhysicsError::InvalidParameter {
                field: "constraint",
                message: "constraint requires two distinct bodies".to_owned(),
            });
        }
        let _ = self.body(body_a)?;
        let _ = self.body(body_b)?;
        let validated = kind.validate()?;
        let con = Constraint {
            body_a,
            body_b,
            kind: validated,
        };
        let (idx, gen) = alloc_slot(
            &mut self.constraint_slots,
            &mut self.constraint_free,
            self.config.max_constraints,
            "constraints",
            con,
        )?;
        self.constraint_count += 1;
        Ok(ConstraintId::from_parts(self.world_id, idx, gen))
    }

    /// Removes a constraint by handle.
    pub fn remove_constraint(&mut self, id: ConstraintId) -> PhysicsResult<Constraint> {
        self.ensure_not_shutdown()?;
        self.check_world(id.world_id())?;
        let removed = free_slot(
            &mut self.constraint_slots,
            &mut self.constraint_free,
            id.index(),
            id.generation(),
        )
        .ok_or(PhysicsError::StaleConstraint(id))?;
        self.constraint_count -= 1;
        Ok(removed)
    }

    /// Advances simulation by accumulating `frame_dt_secs` and executing up to `max_substeps`
    /// fixed timesteps. Returns the number of fixed steps executed.
    pub fn step(&mut self, frame_dt_secs: f64) -> PhysicsResult<u32> {
        self.ensure_not_shutdown()?;
        validate_finite(frame_dt_secs, "frame_dt_secs")?;
        if frame_dt_secs < 0.0 {
            return Err(PhysicsError::InvalidParameter {
                field: "frame_dt_secs",
                message: "frame_dt_secs must be >= 0.0".to_owned(),
            });
        }
        if self.state == PhysicsWorldState::Paused || self.state == PhysicsWorldState::Created {
            return Ok(0);
        }
        if self.state == PhysicsWorldState::Initialized {
            self.state = PhysicsWorldState::Running;
        }
        let max_accum = self.config.fixed_dt_secs * self.config.max_substeps as f64;
        self.accumulator_secs = (self.accumulator_secs + frame_dt_secs).min(max_accum);

        let mut executed = 0u32;
        while self.accumulator_secs + EPSILON >= self.config.fixed_dt_secs
            && executed < self.config.max_substeps
        {
            self.step_fixed(self.config.fixed_dt_secs);
            self.accumulator_secs = (self.accumulator_secs - self.config.fixed_dt_secs).max(0.0);
            executed += 1;
        }
        Ok(executed)
    }

    /// Executes exactly one deterministic fixed simulation step of duration `dt`.
    pub fn step_fixed(&mut self, dt: f64) {
        let step_start = Instant::now();
        let gravity = self.config.gravity;

        // 1. Force integration (semi-implicit Euler).
        for slot in &mut self.body_slots {
            let Some(b) = slot.value.as_mut() else {
                continue;
            };
            match b.kind {
                BodyKind::Dynamic => {
                    if b.sleeping {
                        b.force_acc = Vec3::ZERO;
                        b.torque_acc = Vec3::ZERO;
                        continue;
                    }
                    let accel = gravity * b.gravity_scale + b.force_acc * b.inv_mass;
                    b.linear_velocity += accel * dt;
                    let ang_accel = b.inv_inertia_world().mul_vec3(b.torque_acc);
                    b.angular_velocity += ang_accel * dt;
                    let lin_damp = 1.0 / (1.0 + b.linear_damping * dt);
                    let ang_damp = 1.0 / (1.0 + b.angular_damping * dt);
                    b.linear_velocity = b.linear_velocity * lin_damp;
                    b.angular_velocity = b.angular_velocity * ang_damp;
                    b.force_acc = Vec3::ZERO;
                    b.torque_acc = Vec3::ZERO;
                }
                BodyKind::Kinematic | BodyKind::Static => {
                    b.force_acc = Vec3::ZERO;
                    b.torque_acc = Vec3::ZERO;
                }
            }
        }

        // 2. Broad phase (SAP).
        let bp_start = Instant::now();
        self.finite_entries.clear();
        self.plane_entries.clear();
        for (c_idx, c_slot) in self.collider_slots.iter().enumerate() {
            let Some(col) = c_slot.value.as_ref() else {
                continue;
            };
            let b_idx = col.body.index() as usize;
            let Some(body) = get_slot(&self.body_slots, col.body.index(), col.body.generation())
            else {
                continue;
            };
            let tf = col.world_transform(body.transform());
            if col.shape.is_plane() {
                self.plane_entries.push((c_idx, b_idx));
            } else if let Some(aabb) = col.shape.world_aabb(tf) {
                self.finite_entries.push(BroadPhaseEntry {
                    collider_idx: c_idx,
                    body_idx: b_idx,
                    is_static: body.kind == BodyKind::Static,
                    aabb,
                });
            }
        }
        self.broadphase.compute_pairs(
            &self.finite_entries,
            &self.plane_entries,
            &mut self.candidate_pairs,
        );
        self.last_broadphase_us = bp_start.elapsed().as_micros() as u64;
        self.last_pair_count = self.candidate_pairs.len();

        // 3. Narrow phase.
        let np_start = Instant::now();
        self.manifolds.clear();
        self.sensor_overlaps.clear();
        for &(ca_idx, cb_idx) in &self.candidate_pairs {
            let (Some(ca), Some(cb)) = (
                self.collider_slots[ca_idx].value.as_ref(),
                self.collider_slots[cb_idx].value.as_ref(),
            ) else {
                continue;
            };
            if !ca.filter.compatible(cb.filter) {
                continue;
            }
            let (Some(ba), Some(bb)) = (
                get_slot(&self.body_slots, ca.body.index(), ca.body.generation()),
                get_slot(&self.body_slots, cb.body.index(), cb.body.generation()),
            ) else {
                continue;
            };
            if ba.sleeping && bb.sleeping {
                continue;
            }
            let tfa = ca.world_transform(ba.transform());
            let tfb = cb.world_transform(bb.transform());
            if let Some((normal, points, point_count)) =
                collide_shapes_manifold(ca.shape, tfa, cb.shape, tfb)
            {
                let is_sensor = ca.is_sensor || cb.is_sensor;
                if is_sensor {
                    let ida = ColliderId::from_parts(
                        self.world_id,
                        ca_idx as u32,
                        self.collider_slots[ca_idx].generation,
                    );
                    let idb = ColliderId::from_parts(
                        self.world_id,
                        cb_idx as u32,
                        self.collider_slots[cb_idx].generation,
                    );
                    self.sensor_overlaps.push((ida, idb));
                }
                self.manifolds.push(ContactManifold::from_points(
                    ca_idx,
                    cb_idx,
                    normal,
                    &points[..point_count],
                    is_sensor,
                ));
            }
        }
        self.last_narrowphase_us = np_start.elapsed().as_micros() as u64;
        self.last_contact_count = self.manifolds.len();

        // 4. Solve contacts and constraints on a dense contiguous body buffer.
        let solve_start = Instant::now();
        self.dense_bodies_scratch.clear();
        self.body_slot_to_dense.clear();
        self.body_slot_to_dense.resize(self.body_slots.len(), None);
        for (slot_idx, slot) in self.body_slots.iter().enumerate() {
            if let Some(b) = slot.value.as_ref() {
                self.body_slot_to_dense[slot_idx] = Some(self.dense_bodies_scratch.len());
                self.dense_bodies_scratch.push(b.clone());
            }
        }

        // Wake sleeping dynamic bodies when struck by a moving body.
        let wake_threshold_sq =
            self.config.sleep_linear_threshold * self.config.sleep_linear_threshold * 4.0;
        let mut solver_contacts = Vec::with_capacity(self.manifolds.len());
        for m in &self.manifolds {
            let (Some(ca), Some(cb)) = (
                self.collider_slots[m.collider_a].value.as_ref(),
                self.collider_slots[m.collider_b].value.as_ref(),
            ) else {
                continue;
            };
            let (Some(da), Some(db)) = (
                self.body_slot_to_dense[ca.body.index() as usize],
                self.body_slot_to_dense[cb.body.index() as usize],
            ) else {
                continue;
            };
            if !m.is_sensor {
                let va = self.dense_bodies_scratch[da].linear_velocity.length_sq();
                let vb = self.dense_bodies_scratch[db].linear_velocity.length_sq();
                if self.dense_bodies_scratch[da].sleeping && vb > wake_threshold_sq {
                    self.dense_bodies_scratch[da].wake_up();
                }
                if self.dense_bodies_scratch[db].sleeping && va > wake_threshold_sq {
                    self.dense_bodies_scratch[db].wake_up();
                }
            }
            solver_contacts.push(SolverContact {
                body_a: da,
                body_b: db,
                material: PhysicsMaterial::combine(ca.material, cb.material),
                manifold: m,
            });
        }

        solve_contacts(
            &mut self.dense_bodies_scratch,
            &solver_contacts,
            &self.solver_config,
            &mut self.warm_cache,
        );

        let mut constraint_entries = Vec::with_capacity(self.constraint_count);
        for slot in &self.constraint_slots {
            if let Some(con) = slot.value.as_ref() {
                if let (Some(da), Some(db)) = (
                    self.body_slot_to_dense
                        .get(con.body_a.index() as usize)
                        .and_then(|v| *v),
                    self.body_slot_to_dense
                        .get(con.body_b.index() as usize)
                        .and_then(|v| *v),
                ) {
                    constraint_entries.push((da, db, con.kind));
                }
            }
        }
        if !constraint_entries.is_empty() {
            solve_constraints(
                &mut self.dense_bodies_scratch,
                &constraint_entries,
                self.config.constraint_iterations,
                dt,
            );
        }

        // Write back solved velocities/positions, integrate positions, enforce finiteness, update sleep.
        for (slot_idx, slot) in self.body_slots.iter_mut().enumerate() {
            if let (Some(dense_idx), Some(target)) =
                (self.body_slot_to_dense[slot_idx], slot.value.as_mut())
            {
                let mut b = self.dense_bodies_scratch[dense_idx].clone();
                if b.kind == BodyKind::Dynamic && !b.sleeping {
                    let next_pos = b.position + b.linear_velocity * dt;
                    let next_rot = b.rotation.integrate(b.angular_velocity, dt);
                    if next_pos.is_finite()
                        && b.linear_velocity.is_finite()
                        && b.angular_velocity.is_finite()
                        && next_rot.is_finite()
                    {
                        b.position = next_pos;
                        b.rotation = next_rot;
                    } else {
                        // Fail-safe against numerical explosion / NaN propagation.
                        b.linear_velocity = Vec3::ZERO;
                        b.angular_velocity = Vec3::ZERO;
                    }

                    if b.can_sleep {
                        let lin_ok =
                            b.linear_velocity.length() <= self.config.sleep_linear_threshold;
                        let ang_ok =
                            b.angular_velocity.length() <= self.config.sleep_angular_threshold;
                        if lin_ok && ang_ok {
                            b.sleep_timer += dt;
                            if b.sleep_timer >= self.config.sleep_time_threshold {
                                b.sleep();
                            }
                        } else {
                            b.sleep_timer = 0.0;
                        }
                    }
                } else if b.kind == BodyKind::Kinematic {
                    let next_pos = b.position + b.linear_velocity * dt;
                    let next_rot = b.rotation.integrate(b.angular_velocity, dt);
                    if next_pos.is_finite() && next_rot.is_finite() {
                        b.position = next_pos;
                        b.rotation = next_rot;
                    }
                }
                *target = b;
            }
        }
        self.last_solver_us = solve_start.elapsed().as_micros() as u64;
        self.step_count = self.step_count.saturating_add(1);
        self.bvh_dirty = true;
        self.last_step_us = step_start.elapsed().as_micros() as u64;
    }

    fn ensure_query_bvh(&mut self) {
        if !self.bvh_dirty {
            return;
        }
        self.bvh_items_scratch.clear();
        self.bvh_planes_scratch.clear();
        for (c_idx, c_slot) in self.collider_slots.iter().enumerate() {
            let Some(col) = c_slot.value.as_ref() else {
                continue;
            };
            let Some(body) = get_slot(&self.body_slots, col.body.index(), col.body.generation())
            else {
                continue;
            };
            let tf = col.world_transform(body.transform());
            if col.shape.is_plane() {
                self.bvh_planes_scratch.push(c_idx);
            } else if let Some(aabb) = col.shape.world_aabb(tf) {
                self.bvh_items_scratch.push(BvhItem {
                    collider_idx: c_idx,
                    aabb,
                });
            }
        }
        self.query_bvh.rebuild(&self.bvh_items_scratch);
        self.bvh_dirty = false;
    }

    /// Returns sensor/trigger collider pairs overlapping during the most recent step.
    pub fn sensor_overlaps(&self) -> &[(ColliderId, ColliderId)] {
        &self.sensor_overlaps
    }

    /// Casts a validated ray and returns the closest matching hit within `max_dist`.
    pub fn raycast(
        &mut self,
        ray: Ray,
        max_dist: f64,
        filter: QueryFilter,
    ) -> PhysicsResult<Option<RaycastHit>> {
        self.ensure_not_shutdown()?;
        validate_finite(max_dist, "max_dist")?;
        if max_dist < 0.0 {
            return Err(PhysicsError::InvalidParameter {
                field: "max_dist",
                message: "max_dist must be >= 0.0".to_owned(),
            });
        }
        self.ensure_query_bvh();
        let start = Instant::now();
        let mut best: Option<RaycastHit> = None;
        let mut limit = max_dist;
        let world_id = self.world_id;
        let col_slots = &self.collider_slots;
        let body_slots = &self.body_slots;

        let mut test_collider = |c_idx: usize, cur_limit: f64| -> f64 {
            let Some(col) = col_slots[c_idx].value.as_ref() else {
                return cur_limit;
            };
            if (!filter.include_sensors && col.is_sensor)
                || !col.filter.matches_mask(filter.layer_mask)
            {
                return cur_limit;
            }
            let Some(body) = get_slot(body_slots, col.body.index(), col.body.generation()) else {
                return cur_limit;
            };
            if !filter.include_static && body.kind == BodyKind::Static {
                return cur_limit;
            }
            let tf = col.world_transform(body.transform());
            if let Some((dist, normal)) = raycast_shape_unchecked(ray, cur_limit, col.shape, tf) {
                if dist < cur_limit || best.is_none() {
                    best = Some(RaycastHit {
                        body: col.body,
                        collider: ColliderId::from_parts(
                            world_id,
                            c_idx as u32,
                            col_slots[c_idx].generation,
                        ),
                        distance: dist,
                        point: ray.point_at(dist),
                        normal,
                    });
                    return dist;
                }
            }
            cur_limit
        };

        self.query_bvh.query_ray(ray, limit, |c_idx, cur_limit| {
            limit = test_collider(c_idx, cur_limit);
            limit
        });
        for &c_idx in &self.bvh_planes_scratch {
            limit = test_collider(c_idx, limit);
        }
        self.last_query_us = start.elapsed().as_micros() as u64;
        Ok(best)
    }

    /// Returns all colliders overlapping `shape` at `transform` matching `filter`.
    pub fn overlap_shape(
        &mut self,
        shape: Shape,
        transform: PhysicsTransform,
        filter: QueryFilter,
    ) -> PhysicsResult<Vec<OverlapHit>> {
        self.ensure_not_shutdown()?;
        let valid_shape = shape.validate()?;
        transform.position.validate("position")?;
        let norm_tf = PhysicsTransform::new(
            transform.position,
            transform.rotation.validate_normalized("rotation")?,
        );
        let query_aabb = valid_shape.world_aabb(norm_tf);

        self.ensure_query_bvh();
        let start = Instant::now();
        let mut hits = Vec::new();
        let world_id = self.world_id;
        let col_slots = &self.collider_slots;
        let body_slots = &self.body_slots;

        let mut test_col = |c_idx: usize| {
            let Some(col) = col_slots[c_idx].value.as_ref() else {
                return;
            };
            if (!filter.include_sensors && col.is_sensor)
                || !col.filter.matches_mask(filter.layer_mask)
            {
                return;
            }
            let Some(body) = get_slot(body_slots, col.body.index(), col.body.generation()) else {
                return;
            };
            if !filter.include_static && body.kind == BodyKind::Static {
                return;
            }
            let tf = col.world_transform(body.transform());
            if collide_shapes(valid_shape, norm_tf, col.shape, tf).is_some() {
                hits.push(OverlapHit {
                    body: col.body,
                    collider: ColliderId::from_parts(
                        world_id,
                        c_idx as u32,
                        col_slots[c_idx].generation,
                    ),
                    is_sensor: col.is_sensor,
                });
            }
        };

        if let Some(qa) = query_aabb {
            self.query_bvh.query_aabb(qa, &mut test_col);
        } else {
            for c_idx in 0..col_slots.len() {
                test_col(c_idx);
            }
        }
        for &c_idx in &self.bvh_planes_scratch {
            test_col(c_idx);
        }
        self.last_query_us = start.elapsed().as_micros() as u64;
        Ok(hits)
    }

    /// Returns the closest collider surface distance to `point` matching `filter`.
    pub fn closest_point(
        &mut self,
        point: Vec3,
        filter: QueryFilter,
    ) -> PhysicsResult<Option<DistanceHit>> {
        self.ensure_not_shutdown()?;
        point.validate("point")?;
        self.ensure_query_bvh();
        let start = Instant::now();
        let mut best: Option<DistanceHit> = None;
        let world_id = self.world_id;
        let col_slots = &self.collider_slots;
        let body_slots = &self.body_slots;

        let mut eval = |c_idx: usize| -> Option<f64> {
            let col = col_slots[c_idx].value.as_ref()?;
            if (!filter.include_sensors && col.is_sensor)
                || !col.filter.matches_mask(filter.layer_mask)
            {
                return None;
            }
            let body = get_slot(body_slots, col.body.index(), col.body.generation())?;
            if !filter.include_static && body.kind == BodyKind::Static {
                return None;
            }
            let tf = col.world_transform(body.transform());
            let d = distance_point_to_shape(point, col.shape, tf);
            if best.is_none_or(|b| d < b.distance) {
                best = Some(DistanceHit {
                    body: col.body,
                    collider: ColliderId::from_parts(
                        world_id,
                        c_idx as u32,
                        col_slots[c_idx].generation,
                    ),
                    distance: d,
                });
            }
            Some(d)
        };

        self.query_bvh.query_closest(point, f64::MAX, &mut eval);
        for &c_idx in &self.bvh_planes_scratch {
            let _ = eval(c_idx);
        }
        self.last_query_us = start.elapsed().as_micros() as u64;
        Ok(best)
    }

    /// Returns all live bodies' `(BodyId, PhysicsTransform)` for world synchronization.
    pub fn iter_transforms(&self) -> impl Iterator<Item = (BodyId, PhysicsTransform)> + '_ {
        self.body_slots.iter().enumerate().filter_map(|(i, s)| {
            s.value.as_ref().map(|b| {
                (
                    BodyId::from_parts(self.world_id, i as u32, s.generation),
                    b.transform(),
                )
            })
        })
    }

    /// Returns the world-space AABB for a collider handle, if bounded.
    pub fn collider_aabb(&self, id: ColliderId) -> PhysicsResult<Option<Aabb3>> {
        self.ensure_not_shutdown()?;
        self.check_world(id.world_id())?;
        let col = get_slot(&self.collider_slots, id.index(), id.generation())
            .ok_or(PhysicsError::StaleCollider(id))?;
        let body = self.body(col.body)?;
        Ok(col.shape.world_aabb(col.world_transform(body.transform())))
    }

    /// Estimates heap bytes owned by world tables and scratch buffers.
    pub fn estimated_bytes(&self) -> u64 {
        let bodies = self.body_slots.capacity() * std::mem::size_of::<Slot<RigidBody>>()
            + self.body_free.capacity() * std::mem::size_of::<u32>();
        let cols = self.collider_slots.capacity() * std::mem::size_of::<Slot<Collider>>()
            + self.collider_free.capacity() * std::mem::size_of::<u32>();
        let cons = self.constraint_slots.capacity() * std::mem::size_of::<Slot<Constraint>>()
            + self.constraint_free.capacity() * std::mem::size_of::<u32>();
        let scratch = self.finite_entries.capacity() * std::mem::size_of::<BroadPhaseEntry>()
            + self.plane_entries.capacity() * std::mem::size_of::<(usize, usize)>()
            + self.candidate_pairs.capacity() * std::mem::size_of::<(usize, usize)>()
            + self.manifolds.capacity() * std::mem::size_of::<ContactManifold>()
            + self.sensor_overlaps.capacity() * std::mem::size_of::<(ColliderId, ColliderId)>()
            + self.dense_bodies_scratch.capacity() * std::mem::size_of::<RigidBody>()
            + self.body_slot_to_dense.capacity() * std::mem::size_of::<Option<usize>>();
        (bodies + cols + cons + scratch) as u64
            + self.broadphase.estimated_bytes()
            + self.query_bvh.estimated_bytes()
            + self.warm_cache.estimated_bytes()
    }

    /// Exports a structured [`PhysicsDiagnosticsSnapshot`].
    pub fn diagnostics_snapshot(&self) -> PhysicsDiagnosticsSnapshot {
        let mut active = 0usize;
        let mut sleeping = 0usize;
        for slot in &self.body_slots {
            if let Some(b) = slot.value.as_ref() {
                if b.kind == BodyKind::Dynamic {
                    if b.sleeping {
                        sleeping += 1;
                    } else {
                        active += 1;
                    }
                }
            }
        }
        PhysicsDiagnosticsSnapshot {
            world_id: self.world_id,
            state: self.state,
            body_count: self.body_count,
            active_body_count: active,
            sleeping_body_count: sleeping,
            collider_count: self.collider_count,
            constraint_count: self.constraint_count,
            broadphase_pair_count: self.last_pair_count,
            contact_count: self.last_contact_count,
            sensor_overlap_count: self.sensor_overlaps.len(),
            solver_iterations: self.config.solver_iterations,
            step_count: self.step_count,
            last_step_us: self.last_step_us,
            last_broadphase_us: self.last_broadphase_us,
            last_narrowphase_us: self.last_narrowphase_us,
            last_solver_us: self.last_solver_us,
            last_query_us: self.last_query_us,
            estimated_memory_bytes: self.estimated_bytes(),
        }
    }

    fn check_world(&self, id: PhysicsWorldId) -> PhysicsResult<()> {
        if id != self.world_id {
            return Err(PhysicsError::WorldMismatch {
                expected: id,
                actual: self.world_id,
            });
        }
        Ok(())
    }
}

impl Default for PhysicsWorld {
    fn default() -> Self {
        Self::new()
    }
}

fn alloc_slot<T>(
    slots: &mut Vec<Slot<T>>,
    free: &mut VecDeque<u32>,
    max_items: usize,
    kind: &'static str,
    value: T,
) -> PhysicsResult<(u32, NonZeroU32)> {
    if let Some(idx) = free.pop_front() {
        let slot = &mut slots[idx as usize];
        slot.value = Some(value);
        return Ok((idx, slot.generation));
    }
    if slots.len() >= max_items {
        return Err(PhysicsError::CapacityExceeded {
            kind,
            limit: max_items,
        });
    }
    let idx = slots.len() as u32;
    let gen = NonZeroU32::MIN;
    slots.push(Slot {
        generation: gen,
        retired: false,
        value: Some(value),
    });
    Ok((idx, gen))
}

fn free_slot<T>(
    slots: &mut [Slot<T>],
    free: &mut VecDeque<u32>,
    idx: u32,
    gen: NonZeroU32,
) -> Option<T> {
    let slot = slots.get_mut(idx as usize)?;
    if slot.retired || slot.generation != gen {
        return None;
    }
    let value = slot.value.take()?;
    if let Some(next_gen) = slot.generation.checked_add(1) {
        slot.generation = next_gen;
        free.push_back(idx);
    } else {
        slot.retired = true;
    }
    Some(value)
}

fn get_slot<T>(slots: &[Slot<T>], idx: u32, gen: NonZeroU32) -> Option<&T> {
    let slot = slots.get(idx as usize)?;
    if slot.retired || slot.generation != gen {
        return None;
    }
    slot.value.as_ref()
}

fn get_slot_mut<T>(slots: &mut [Slot<T>], idx: u32, gen: NonZeroU32) -> Option<&mut T> {
    let slot = slots.get_mut(idx as usize)?;
    if slot.retired || slot.generation != gen {
        return None;
    }
    slot.value.as_mut()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_slot_retires_permanently_at_max_generation() {
        let mut world = PhysicsWorld::with_config(
            PhysicsWorldId::from_raw(77),
            PhysicsConfig {
                max_bodies: 4,
                ..PhysicsConfig::default()
            },
        )
        .unwrap();
        let b = world
            .add_body(RigidBodyDescriptor::dynamic_at(Vec3::ZERO, 1.0))
            .unwrap();
        world.body_slots[b.index() as usize].generation = NonZeroU32::MAX;
        let max_id = BodyId::from_parts(world.world_id(), b.index(), NonZeroU32::MAX);

        let _ = world.remove_body(max_id).unwrap();
        assert!(world.body_slots[b.index() as usize].retired);
        assert!(world.body_free.is_empty());
        assert_eq!(
            world.body(max_id).unwrap_err(),
            PhysicsError::StaleBody(max_id)
        );

        let next = world
            .add_body(RigidBodyDescriptor::dynamic_at(Vec3::ZERO, 1.0))
            .unwrap();
        assert_eq!(next.index(), 1);
        assert_eq!(next.generation(), NonZeroU32::MIN);
    }
}

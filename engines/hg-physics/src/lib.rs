//! # `hg-physics` — HG Physics Engine
//!
//! Safe (`#![forbid(unsafe_code)]`), deterministic, `LGPL-3.0-or-later` rigid-body physics,
//! collision detection, response, query, and lifecycle runtime for the HG Platform.
//!
//! ## Conventions
//! - **Coordinate system:** Right-handed, Y-up (`+X` right, `+Y` up, `+Z` forward).
//! - **Units:** SI (`m`, `kg`, `s`, `rad`). Default gravity: `(0.0, -9.81, 0.0) m/s²`.
//! - **Determinism:** Identical inputs produce deterministic execution on the same binary and target
//!   (bitwise cross-platform determinism is **not** claimed).
//!
//! ## Licensing Boundary
//! Licensed under `LGPL-3.0-or-later`. MIT-licensed launcher crates (`apps/hg-launcher`,
//! `crates/*`, `runtimes/hg-native-client`) must never depend on `hg-physics`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod body;
pub mod broadphase;
pub mod bvh;
pub mod constraints;
pub mod diagnostics;
pub mod error;
pub mod integration;
pub mod math;
pub mod narrowphase;
pub mod query;
pub mod shape;
pub mod solver;
pub mod world;

pub use body::{BodyId, BodyKind, PhysicsMaterial, PhysicsWorldId, RigidBody, RigidBodyDescriptor};
pub use broadphase::{BroadPhaseEntry, BroadPhaseSap};
pub use bvh::{Bvh, BvhItem};
pub use constraints::{Constraint, ConstraintId, ConstraintKind};
pub use diagnostics::{PhysicsDiagnosticsSnapshot, PhysicsWorldState};
pub use error::{PhysicsError, PhysicsResult};
pub use integration::{PhysicsEngineSubsystem, PhysicsWorldHook, PHYSICS_ENGINE_SUBSYSTEM_ID};
pub use math::{Mat3, PhysicsTransform, Quat, Vec3, EPSILON};
pub use narrowphase::{
    collide_shapes, collide_shapes_manifold, ContactManifold, ContactPoint, MAX_MANIFOLD_POINTS,
};
pub use query::{
    distance_point_to_shape, raycast_shape, DistanceHit, OverlapHit, QueryFilter, Ray, RaycastHit,
};
pub use shape::{Aabb3, Collider, ColliderDescriptor, ColliderId, CollisionFilter, Shape};
pub use solver::{CachedImpulse, SolverConfig, WarmStartCache, WarmStartKey};
pub use world::{
    PhysicsConfig, PhysicsWorld, DEFAULT_GRAVITY, DEFAULT_MAX_BODIES, DEFAULT_MAX_COLLIDERS,
    DEFAULT_MAX_CONSTRAINTS,
};

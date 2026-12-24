//! Structured diagnostics and observability snapshot for the HG Physics Engine.

use serde::{Deserialize, Serialize};

use crate::body::PhysicsWorldId;

/// Lifecycle state of a [`crate::world::PhysicsWorld`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PhysicsWorldState {
    /// Constructed, not yet initialized.
    Created,
    /// Initialized and ready to simulate.
    Initialized,
    /// Actively advancing simulation steps.
    Running,
    /// Simulation paused (steps are no-ops until resumed).
    Paused,
    /// Shut down; rejects further mutations and queries.
    ShutDown,
}

/// Serializable diagnostics snapshot exported by HG Physics Engine.
///
/// Contains only bounded structural counters and timings — never private paths,
/// credentials, or sensitive runtime state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhysicsDiagnosticsSnapshot {
    /// Owning world identifier.
    pub world_id: PhysicsWorldId,
    /// Current lifecycle state.
    pub state: PhysicsWorldState,
    /// Total live bodies (static + dynamic + kinematic).
    pub body_count: usize,
    /// Live dynamic bodies currently awake.
    pub active_body_count: usize,
    /// Live dynamic bodies currently sleeping.
    pub sleeping_body_count: usize,
    /// Total live colliders.
    pub collider_count: usize,
    /// Total live constraints.
    pub constraint_count: usize,
    /// Broad-phase candidate pairs produced in the last step.
    pub broadphase_pair_count: usize,
    /// Narrow-phase contacts produced in the last step.
    pub contact_count: usize,
    /// Trigger/sensor overlap events produced in the last step.
    pub sensor_overlap_count: usize,
    /// Configured sequential-impulse solver iterations per step.
    pub solver_iterations: u32,
    /// Total fixed simulation steps executed since initialization/reset.
    pub step_count: u64,
    /// Last full fixed-step duration in microseconds.
    pub last_step_us: u64,
    /// Last broad-phase duration in microseconds.
    pub last_broadphase_us: u64,
    /// Last narrow-phase duration in microseconds.
    pub last_narrowphase_us: u64,
    /// Last solver duration in microseconds.
    pub last_solver_us: u64,
    /// Last spatial query duration in microseconds.
    pub last_query_us: u64,
    /// Estimated heap bytes held by world vectors and scratch buffers.
    pub estimated_memory_bytes: u64,
}

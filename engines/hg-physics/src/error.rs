//! Structured error types for the HG Physics Engine.

use thiserror::Error;

use crate::body::{BodyId, PhysicsWorldId};
use crate::constraints::ConstraintId;
use crate::shape::ColliderId;

/// Result alias for HG Physics Engine operations.
pub type PhysicsResult<T> = Result<T, PhysicsError>;

/// Structured errors returned by HG Physics Engine APIs.
#[derive(Debug, Error, PartialEq)]
pub enum PhysicsError {
    /// Handle belongs to a different [`PhysicsWorldId`] than the receiving world.
    #[error("Physics handle belongs to world {expected:?}, not world {actual:?}")]
    WorldMismatch {
        /// World ID encoded in the handle.
        expected: PhysicsWorldId,
        /// World ID receiving the call.
        actual: PhysicsWorldId,
    },

    /// Body handle is stale (removed, recycled, or never allocated).
    #[error("Stale or invalid body handle {0:?}")]
    StaleBody(BodyId),

    /// Collider handle is stale (removed, recycled, or never allocated).
    #[error("Stale or invalid collider handle {0:?}")]
    StaleCollider(ColliderId),

    /// Constraint handle is stale (removed or never allocated).
    #[error("Stale or invalid constraint handle {0:?}")]
    StaleConstraint(ConstraintId),

    /// Operation is not permitted while the physics world is in its current lifecycle state.
    #[error("Physics world {world_id:?} is {state}; operation is not permitted")]
    InvalidLifecycleState {
        /// Owning world ID.
        world_id: PhysicsWorldId,
        /// Human-readable lifecycle state name.
        state: &'static str,
    },

    /// A non-finite floating-point value (NaN or Inf) was supplied.
    #[error("Non-finite numeric value for '{field}'")]
    NonFiniteValue {
        /// Name of the invalid parameter or field.
        field: &'static str,
    },

    /// Invalid configuration or physical parameter (e.g., negative mass, zero radius).
    #[error("Invalid physics parameter '{field}': {message}")]
    InvalidParameter {
        /// Parameter name.
        field: &'static str,
        /// Detail describing the violated invariant.
        message: String,
    },

    /// World reached its configured upper bound for bodies, colliders, or constraints.
    #[error("Physics capacity exceeded ({kind}: limit {limit})")]
    CapacityExceeded {
        /// Resource name.
        kind: &'static str,
        /// Configured hard limit.
        limit: usize,
    },

    /// Referenced dynamic body operation was called on a static or non-matching body.
    #[error("Body {body:?} does not support this operation ({reason})")]
    UnsupportedBodyOperation {
        /// Target body handle.
        body: BodyId,
        /// Reason the operation was rejected.
        reason: &'static str,
    },

    /// A [`PhysicsWorldHook`](crate::integration::PhysicsWorldHook) returned an error.
    #[error("Physics world hook failed during {phase}: {message}")]
    HookFailed {
        /// Lifecycle phase (`init`, `step`, `shutdown`).
        phase: &'static str,
        /// Error detail.
        message: String,
    },
}

//! Error types for the HG Entity Engine.

use std::any::type_name;

use thiserror::Error;

use crate::entity::{EntityId, EntityLifecycleState, EntityWorldId};
use crate::system::EntitySystemId;

/// Result alias for HG Entity Engine operations.
pub type EntityResult<T> = Result<T, EntityError>;

/// Structured errors returned by HG Entity Engine APIs.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum EntityError {
    /// Handle belongs to a different [`EntityWorldId`] than the target world.
    #[error("Entity handle {entity:?} belongs to world {expected:?}, not world {actual:?}")]
    WorldMismatch {
        /// The handle passed by the caller.
        entity: EntityId,
        /// The world ID encoded in the handle.
        expected: EntityWorldId,
        /// The world ID receiving the call.
        actual: EntityWorldId,
    },

    /// Entity handle is stale (destroyed, recycled, or never allocated).
    #[error("Stale or invalid entity handle {0:?}")]
    StaleEntity(EntityId),

    /// Operation requires the entity to be in a different lifecycle state.
    #[error("Entity {entity:?} is in state {state:?}; operation is not permitted")]
    InvalidLifecycleState {
        /// Target entity handle.
        entity: EntityId,
        /// Current lifecycle state of the entity.
        state: EntityLifecycleState,
    },

    /// The world has already been closed/shut down.
    #[error("Entity world {0:?} is closed")]
    WorldClosed(EntityWorldId),

    /// Entity or component storage reached its configured upper bound.
    #[error("Entity engine capacity exceeded ({kind}: limit {limit})")]
    CapacityExceeded {
        /// Name of the bounded resource.
        kind: &'static str,
        /// Configured hard limit.
        limit: usize,
    },

    /// Component type was registered more than once in the same world.
    #[error("Component type '{0}' is already registered")]
    ComponentAlreadyRegistered(&'static str),

    /// Caller accessed a component type that has not been registered.
    #[error("Component type '{0}' is not registered")]
    UnregisteredComponent(&'static str),

    /// Conflicting simultaneous borrow (e.g., querying `(&mut A, &mut A)` or nested borrow).
    #[error("Component borrow conflict for type '{0}'")]
    ComponentBorrowConflict(&'static str),

    /// Attempted to register a duplicate system ID.
    #[error("System '{0}' is already registered")]
    DuplicateSystem(EntitySystemId),

    /// A system declared a dependency on an unregistered system ID.
    #[error("System '{system}' depends on missing system '{dependency}'")]
    MissingSystemDependency {
        /// System declaring the dependency.
        system: EntitySystemId,
        /// Unregistered dependency ID.
        dependency: EntitySystemId,
    },

    /// A system dependency cycle was detected during topological scheduling.
    #[error("Circular system dependency detected: {0}")]
    CircularSystemDependency(String),

    /// A system depends on itself.
    #[error("System '{0}' cannot depend on itself")]
    SelfSystemDependency(EntitySystemId),

    /// Caller referenced a system ID that is not registered.
    #[error("System '{0}' is not registered")]
    SystemNotFound(EntitySystemId),

    /// System execution returned an error.
    #[error("System '{system}' failed during {phase}: {message}")]
    SystemFailed {
        /// Failing system ID.
        system: EntitySystemId,
        /// Lifecycle phase (`init`, `run`, `shutdown`).
        phase: &'static str,
        /// Error detail.
        message: String,
    },

    /// Invalid configuration parameter supplied to the entity engine.
    #[error("Invalid entity configuration: {0}")]
    InvalidConfig(String),
}

impl EntityError {
    /// Convenience helper building [`EntityError::UnregisteredComponent`] for `T`.
    pub fn unregistered<T>() -> Self {
        Self::UnregisteredComponent(type_name::<T>())
    }

    /// Convenience helper building [`EntityError::ComponentBorrowConflict`] for `T`.
    pub fn borrow_conflict<T>() -> Self {
        Self::ComponentBorrowConflict(type_name::<T>())
    }
}

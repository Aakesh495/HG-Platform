//! Central error types for `hg-core`.

use thiserror::Error;

use crate::lifecycle::EngineState;
use crate::subsystem::SubsystemId;

/// Typed errors returned when validating [`EngineConfig`](crate::EngineConfig).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ConfigError {
    /// Engine name was empty or contained only whitespace.
    #[error("engine name must not be empty or whitespace-only")]
    EmptyEngineName,
    /// Engine name exceeded the maximum supported byte length.
    #[error("engine name length {len} exceeds maximum of {max} bytes")]
    EngineNameTooLong {
        /// Actual UTF-8 byte length.
        len: usize,
        /// Maximum permitted UTF-8 byte length.
        max: usize,
    },
    /// Lifecycle event history capacity fell outside valid bounds.
    #[error("lifecycle history capacity {value} must be within {min}..={max}")]
    InvalidHistoryCapacity {
        /// Provided capacity.
        value: usize,
        /// Minimum allowed capacity.
        min: usize,
        /// Maximum allowed capacity.
        max: usize,
    },
    /// Fixed simulation tick frequency fell outside valid bounds.
    #[error("fixed tick frequency {value} Hz must be within {min}..={max}")]
    InvalidFixedTickHz {
        /// Provided tick rate in Hz.
        value: u32,
        /// Minimum allowed tick rate.
        min: u32,
        /// Maximum allowed tick rate.
        max: u32,
    },
    /// Maximum accepted wall-clock frame delta fell outside valid bounds.
    #[error("max frame delta {value} ms must be within {min}..={max}")]
    InvalidMaxFrameDtMs {
        /// Provided maximum delta in milliseconds.
        value: u32,
        /// Minimum allowed delta in milliseconds.
        min: u32,
        /// Maximum allowed delta in milliseconds.
        max: u32,
    },
    /// Maximum simulation catch-up steps per frame fell outside valid bounds.
    #[error("max steps per frame {value} must be within {min}..={max}")]
    InvalidMaxStepsPerFrame {
        /// Provided step cap.
        value: u32,
        /// Minimum allowed step cap.
        min: u32,
        /// Maximum allowed step cap.
        max: u32,
    },
    /// Optional target frame cap fell outside valid bounds.
    #[error("target frame frequency {value} Hz must be within {min}..={max}")]
    InvalidTargetFrameHz {
        /// Provided frame rate cap in Hz.
        value: u32,
        /// Minimum allowed frame rate cap.
        min: u32,
        /// Maximum allowed frame rate cap.
        max: u32,
    },
}

/// Central error type for all `hg-core` operations.
///
/// Mirrors the `thiserror` error pattern used across the HG Platform workspace
/// (for example `hg_runtime_api::RuntimeError`).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EngineError {
    /// Configuration validation failed.
    #[error("invalid engine configuration: {0}")]
    Config(#[from] ConfigError),
    /// Requested lifecycle state transition is not permitted by the state matrix.
    #[error("invalid engine state transition: {from:?} -> {to:?}")]
    InvalidTransition {
        /// Current state when the transition was attempted.
        from: EngineState,
        /// Disallowed destination state.
        to: EngineState,
    },
    /// A cleanup operation failed or panicked during engine shutdown.
    #[error("engine shutdown cleanup failed: {message}")]
    ShutdownFailed {
        /// Human-readable description of the cleanup failure.
        message: String,
    },
    /// Attempted to register a subsystem with a duplicate ID or Rust type.
    #[error("duplicate subsystem registered: {id}")]
    DuplicateSubsystem {
        /// Conflicting subsystem identifier.
        id: SubsystemId,
    },
    /// A subsystem declared itself as its own dependency.
    #[error("subsystem '{subsystem}' cannot depend on itself")]
    SelfDependency {
        /// Offending subsystem identifier.
        subsystem: SubsystemId,
    },
    /// A subsystem declared a dependency that is not registered.
    #[error("subsystem '{subsystem}' depends on missing subsystem '{dependency}'")]
    MissingDependency {
        /// Subsystem declaring the missing dependency.
        subsystem: SubsystemId,
        /// Missing dependency identifier.
        dependency: SubsystemId,
    },
    /// Subsystem dependency graph contains a cycle.
    #[error("circular subsystem dependency detected: {}", format_cycle(cycle))]
    CyclicDependency {
        /// Subsystem identifiers participating in the cycle.
        cycle: Vec<SubsystemId>,
    },
    /// Attempted to register a subsystem after the registry was resolved or initialized.
    #[error("cannot register subsystem '{id}' after registry has been locked ({reason})")]
    RegistryLocked {
        /// Subsystem identifier that could not be registered.
        id: SubsystemId,
        /// Reason the registry is locked.
        reason: &'static str,
    },
    /// One or more subsystems failed during initialization.
    #[error("subsystem '{subsystem}' initialization failed: {message}")]
    SubsystemInitFailed {
        /// Failing subsystem identifier.
        subsystem: SubsystemId,
        /// Primary initialization error message.
        message: String,
        /// Any secondary errors encountered while unwinding initialized subsystems.
        cleanup_errors: Vec<String>,
    },
    /// One or more subsystems failed during startup.
    #[error("subsystem '{subsystem}' start failed: {message}")]
    SubsystemStartFailed {
        /// Failing subsystem identifier.
        subsystem: SubsystemId,
        /// Primary start error message.
        message: String,
        /// Any secondary errors encountered while unwinding subsystems.
        cleanup_errors: Vec<String>,
    },
    /// One or more subsystems failed during shutdown.
    #[error("subsystem shutdown encountered errors: {}", errors.join("; "))]
    SubsystemShutdownFailed {
        /// All collected shutdown error messages.
        errors: Vec<String>,
    },
    /// A subscriber queue rejected an event because it is at capacity under `RejectNewest`.
    #[error("event queue is full (capacity {capacity})")]
    EventQueueFull {
        /// Configured bounded capacity per subscriber.
        capacity: usize,
    },
    /// Attempted to register an event channel configuration with zero capacity.
    #[error("event channel capacity must be at least 1")]
    InvalidEventCapacity,
    /// Attempted to register an event type whose channel already exists.
    #[error("event type '{type_name}' is already registered on the event bus")]
    EventTypeAlreadyRegistered {
        /// Rust type name of the conflicting event.
        type_name: &'static str,
    },
    /// Worker pool task queue is full and rejected a submission.
    #[error("worker pool queue is full (capacity {capacity})")]
    WorkerQueueFull {
        /// Configured bounded queue capacity.
        capacity: usize,
    },
    /// Worker pool is shutting down and no longer accepts new tasks.
    #[error("worker pool is shutting down")]
    PoolShuttingDown,
    /// Invalid worker pool configuration.
    #[error("invalid worker pool configuration: {message}")]
    InvalidWorkerConfig {
        /// Description of the invalid configuration setting.
        message: String,
    },
    /// Failed to spawn a worker OS thread.
    #[error("failed to spawn worker thread '{name}': {message}")]
    WorkerSpawnFailed {
        /// Thread name that failed to spawn.
        name: String,
        /// OS error message.
        message: String,
    },
    /// Presented resource handle is invalid, expired, or from a prior generation.
    #[error("invalid or stale resource handle (slot {slot}, generation {generation})")]
    InvalidResourceHandle {
        /// Slot index carried by the handle.
        slot: u32,
        /// Generation carried by the handle.
        generation: u32,
    },
    /// Resource store has reached its configured entry limit.
    #[error("resource store for '{subsystem}' is full (capacity {capacity})")]
    ResourceCapacityExceeded {
        /// Owning subsystem identifier.
        subsystem: SubsystemId,
        /// Maximum allowed live entries.
        capacity: usize,
    },
    /// Attempted to register a resource with a logical key that already exists.
    #[error("duplicate resource key '{key}' in subsystem '{subsystem}'")]
    DuplicateResourceKey {
        /// Owning subsystem identifier.
        subsystem: SubsystemId,
        /// Conflicting logical key.
        key: String,
    },
    /// Resource failed validation via a [`ResourceValidator`](crate::ResourceValidator).
    #[error("resource validation failed for '{key}': {message}")]
    ResourceValidationFailed {
        /// Logical key (or empty string if unnamed).
        key: String,
        /// Validation error message.
        message: String,
    },
    /// Attempted to remove a resource while active references still pin it.
    #[error("resource '{key}' is still in use (ref_count = {ref_count})")]
    ResourceInUse {
        /// Logical key (or empty string if unnamed).
        key: String,
        /// Current active reference count.
        ref_count: u32,
    },
    /// Resource lifecycle state does not allow the requested operation.
    #[error("invalid resource state for operation: {message}")]
    InvalidResourceState {
        /// Diagnostic description.
        message: String,
    },
    /// Invalid memory budget configuration.
    #[error("invalid memory budget configuration: {message}")]
    InvalidBudgetConfig {
        /// Description of the invalid setting.
        message: String,
    },
    /// Memory budget operation referenced an unregistered subsystem.
    #[error("unknown memory budget subsystem '{subsystem}'")]
    UnknownBudgetSubsystem {
        /// Unregistered subsystem identifier.
        subsystem: SubsystemId,
    },
    /// Memory reservation would exceed a subsystem or global hard limit.
    #[error(
        "memory budget exceeded for '{subsystem}' (requested {requested_bytes} bytes, used {used_bytes}, limit {limit_bytes})"
    )]
    MemoryBudgetExceeded {
        /// Subsystem whose reservation failed.
        subsystem: SubsystemId,
        /// Bytes requested.
        requested_bytes: u64,
        /// Current usage before the failed request.
        used_bytes: u64,
        /// Hard limit that would have been exceeded.
        limit_bytes: u64,
    },
    /// General engine failure with a diagnostic message.
    #[error("engine failure: {message}")]
    Failed {
        /// Human-readable description of the failure.
        message: String,
    },
}

fn format_cycle(cycle: &[SubsystemId]) -> String {
    let mut out = String::new();
    for (idx, id) in cycle.iter().enumerate() {
        if idx > 0 {
            out.push_str(" -> ");
        }
        out.push_str(id.as_str());
    }
    out
}

/// Convenience result alias using [`EngineError`].
pub type EngineResult<T> = Result<T, EngineError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_messages_are_clear_and_informative() {
        let cfg_err: EngineError = ConfigError::EmptyEngineName.into();
        assert!(cfg_err.to_string().contains("invalid engine configuration"));
        assert!(cfg_err.to_string().contains("empty"));

        let tr_err = EngineError::InvalidTransition {
            from: EngineState::Created,
            to: EngineState::Running,
        };
        assert_eq!(
            tr_err.to_string(),
            "invalid engine state transition: Created -> Running"
        );

        let sd_err = EngineError::ShutdownFailed {
            message: "flush failed".to_owned(),
        };
        assert!(sd_err.to_string().contains("flush failed"));
    }
}

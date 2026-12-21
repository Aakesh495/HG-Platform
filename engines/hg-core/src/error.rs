//! Central error types for `hg-core`.

use thiserror::Error;

use crate::lifecycle::EngineState;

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
    /// General engine failure with a diagnostic message.
    #[error("engine failure: {message}")]
    Failed {
        /// Human-readable description of the failure.
        message: String,
    },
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

//! Typed error types for the HG Scripting Engine.

use std::path::PathBuf;

use thiserror::Error;

use crate::permissions::ScriptCapability;
use crate::script::{ScriptId, ScriptLifecycleState};

/// Result alias used throughout `hg-scripting-engine`.
pub type ScriptResult<T> = Result<T, ScriptError>;

/// Central error enum returned by HG Scripting Engine operations.
#[derive(Debug, Error)]
pub enum ScriptError {
    /// Invalid scripting engine configuration parameter.
    #[error("invalid scripting engine configuration for '{field}': {message}")]
    InvalidConfig {
        /// Offending field name.
        field: &'static str,
        /// Human-readable validation failure.
        message: String,
    },

    /// Malformed or reserved script identifier.
    #[error("invalid script id '{raw}': {reason}")]
    InvalidScriptId {
        /// Raw input string.
        raw: String,
        /// Reason rejected.
        reason: String,
    },

    /// Invalid SemVer string or constraint.
    #[error("invalid script version '{raw}': {reason}")]
    InvalidVersion {
        /// Raw version or requirement string.
        raw: String,
        /// Reason rejected.
        reason: String,
    },

    /// Manifest failed strict validation.
    #[error("invalid script manifest: {0}")]
    InvalidManifest(String),

    /// Unsupported manifest format version.
    #[error("unsupported script manifest format version {found} (expected {expected})")]
    UnsupportedFormatVersion {
        /// Version declared by manifest.
        found: u32,
        /// Version supported by this engine build.
        expected: u32,
    },

    /// Incompatible HG Script API or engine version.
    #[error("incompatible version for script '{script_id}': {reason}")]
    IncompatibleVersion {
        /// Script identifier.
        script_id: ScriptId,
        /// Compatibility failure summary.
        reason: String,
    },

    /// Duplicate script ID registration attempt.
    #[error("duplicate script id '{0}'")]
    DuplicateScript(ScriptId),

    /// Script ID not registered.
    #[error("script '{0}' not found")]
    ScriptNotFound(ScriptId),

    /// Parent mod missing, incompatible, or not in a valid state.
    #[error("parent mod '{mod_id}' error for script '{script_id}': {reason}")]
    ParentModError {
        /// Script identifier.
        script_id: ScriptId,
        /// Parent mod identifier.
        mod_id: String,
        /// Failure detail.
        reason: String,
    },

    /// Requested capability denied by host policy or parent mod permissions.
    #[error("capability forbidden for script '{script_id}': {reason}")]
    CapabilityForbidden {
        /// Script identifier.
        script_id: ScriptId,
        /// Reason denied.
        reason: String,
    },

    /// Runtime permission check failed at the host API boundary.
    #[error("permission denied for script '{script_id}': missing capability {capability:?}")]
    PermissionDenied {
        /// Calling script.
        script_id: ScriptId,
        /// Missing capability token.
        capability: ScriptCapability,
    },

    /// Illegal lifecycle transition.
    #[error("invalid lifecycle transition for script '{script_id}': {from:?} -> {to:?}")]
    InvalidTransition {
        /// Script identifier.
        script_id: ScriptId,
        /// Current state.
        from: ScriptLifecycleState,
        /// Attempted target state.
        to: ScriptLifecycleState,
    },

    /// Hard capacity bound reached.
    #[error("capacity exceeded for {kind}: limit is {limit}")]
    CapacityExceeded {
        /// Resource kind label.
        kind: &'static str,
        /// Configured hard cap.
        limit: usize,
    },

    /// Bounded scheduler queue is full.
    #[error("script scheduler queue full (capacity {capacity})")]
    QueueFull {
        /// Configured queue capacity.
        capacity: usize,
    },

    /// Script exhausted its cooperative fuel budget.
    #[error("script '{script_id}' exceeded execution fuel budget")]
    OutOfFuel {
        /// Offending script identifier.
        script_id: ScriptId,
    },

    /// Guest WebAssembly trap (e.g., stack overflow, unreachable, OOB memory).
    #[error("script '{script_id}' trapped: {message}")]
    Trap {
        /// Offending script identifier.
        script_id: ScriptId,
        /// Sanitized trap message.
        message: String,
    },

    /// Script runtime initialization, compilation, or execution failure.
    #[error("runtime error in script '{script_id}': {message}")]
    Runtime {
        /// Offending script identifier.
        script_id: ScriptId,
        /// Failure detail.
        message: String,
    },

    /// Event subscription, dispatch, recursion, or queue failure.
    #[error("script event error: {0}")]
    EventError(String),

    /// Storage or configuration isolation/validation error.
    #[error("script storage error for '{script_id}': {message}")]
    StorageError {
        /// Offending script identifier.
        script_id: ScriptId,
        /// Failure detail.
        message: String,
    },

    /// Unsafe filesystem path rejected.
    #[error("unsafe script path rejected: {0}")]
    UnsafePath(String),

    /// Hot reload validation, pinned resource, or activation failure.
    #[error("hot reload failed for script '{script_id}': {reason}")]
    HotReloadFailed {
        /// Offending script identifier.
        script_id: ScriptId,
        /// Failure detail (including rollback outcome).
        reason: String,
    },

    /// Networking compatibility payload validation error.
    #[error("script networking compatibility error: {0}")]
    NetworkingError(String),

    /// Underlying filesystem I/O failure.
    #[error("I/O error during {context} ({path}): {source}")]
    Io {
        /// Operation description.
        context: &'static str,
        /// Relevant path.
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },
}

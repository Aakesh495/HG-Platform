//! Structured error types for the HG Mod Engine.

use std::path::PathBuf;

use thiserror::Error;

use crate::identity::ModId;
use crate::lifecycle::ModState;
use crate::permissions::ModCapability;

/// Convenience result alias for HG Mod Engine operations.
pub type ModResult<T> = Result<T, ModError>;

/// Structured errors returned across all HG Mod Engine modules.
#[derive(Debug, Error)]
pub enum ModError {
    /// Invalid engine configuration parameter.
    #[error("Invalid mod engine configuration for '{field}': {message}")]
    InvalidConfig {
        /// Configuration field name.
        field: &'static str,
        /// Reason validation failed.
        message: String,
    },

    /// Malformed, empty, overly long, or reserved mod identifier.
    #[error("Invalid mod identifier '{raw}': {reason}")]
    InvalidModId {
        /// Rejected identifier value.
        raw: String,
        /// Explanation.
        reason: String,
    },

    /// Invalid semantic version or version constraint.
    #[error("Invalid version specification '{raw}': {reason}")]
    InvalidVersion {
        /// Rejected string.
        raw: String,
        /// Explanation.
        reason: String,
    },

    /// Manifest JSON failed strict schema validation.
    #[error("Invalid mod manifest: {0}")]
    InvalidManifest(String),

    /// Unsupported package format version.
    #[error("Unsupported package format version {found} (supported: {expected})")]
    UnsupportedFormatVersion {
        /// Version declared by package.
        found: u32,
        /// Version supported by this engine.
        expected: u32,
    },

    /// Mod requires an incompatible HG Engine version or HG Mod API version.
    #[error("Compatibility mismatch for mod '{mod_id}': {reason}")]
    IncompatibleVersion {
        /// Offending mod ID.
        mod_id: ModId,
        /// Exact mismatch description.
        reason: String,
    },

    /// Duplicate mod identifier detected in registry or package set.
    #[error("Duplicate mod identifier: '{0}'")]
    DuplicateMod(ModId),

    /// Referenced mod is not registered or installed.
    #[error("Unknown mod: '{0}'")]
    ModNotFound(ModId),

    /// Archive failed security, structure, or size validation.
    #[error("Archive security error: {0}")]
    ArchiveSecurity(String),

    /// Path failed confinement, canonicalization, symlink, reparse, or Windows-name checks.
    #[error("Unsafe path rejected: {0}")]
    UnsafePath(String),

    /// Package is unsigned and host policy forbids unsigned local packages.
    #[error("Unsigned mod package rejected for '{mod_id}': {reason}")]
    UnsignedPackageRejected {
        /// Mod ID or redacted package label.
        mod_id: String,
        /// Actionable explanation and policy guidance.
        reason: String,
    },

    /// SHA-256 content integrity check failed.
    #[error("Integrity verification failed for '{file}': expected {expected}, got {actual}")]
    IntegrityMismatch {
        /// Relative logical file path.
        file: String,
        /// Expected lowercase hex digest.
        expected: String,
        /// Actual computed lowercase hex digest.
        actual: String,
    },

    /// Missing required dependency during graph resolution.
    #[error("Mod '{mod_id}' requires missing dependency '{dependency}' ({requirement})")]
    MissingDependency {
        /// Dependent mod.
        mod_id: ModId,
        /// Missing dependency mod ID.
        dependency: ModId,
        /// SemVer requirement declared.
        requirement: String,
    },

    /// Dependency is present but does not satisfy the declared SemVer range.
    #[error("Mod '{mod_id}' requires '{dependency}' {requirement}, found {found}")]
    DependencyVersionMismatch {
        /// Dependent mod.
        mod_id: ModId,
        /// Dependency mod ID.
        dependency: ModId,
        /// Required version range.
        requirement: String,
        /// Available version.
        found: String,
    },

    /// Two enabled mods explicitly conflict with each other.
    #[error("Mod conflict: '{mod_id}' conflicts with '{conflicts_with}' ({requirement})")]
    Conflict {
        /// Declaring mod.
        mod_id: ModId,
        /// Conflicting mod.
        conflicts_with: ModId,
        /// Conflicting SemVer range.
        requirement: String,
    },

    /// Circular dependency cycle detected.
    #[error("Circular mod dependency detected: {cycle}")]
    CircularDependency {
        /// Deterministic cycle path (e.g., `a -> b -> a`).
        cycle: String,
    },

    /// Invalid lifecycle transition attempted.
    #[error("Invalid lifecycle transition for mod '{mod_id}': {from:?} -> {to:?}")]
    InvalidTransition {
        /// Mod ID.
        mod_id: ModId,
        /// Current state.
        from: ModState,
        /// Disallowed next state.
        to: ModState,
    },

    /// Calling mod lacks a required capability.
    #[error("Permission denied for mod '{mod_id}': missing capability {capability:?}")]
    PermissionDenied {
        /// Calling mod ID.
        mod_id: ModId,
        /// Required capability.
        capability: ModCapability,
    },

    /// Attempted to request a forbidden or unapproved privilege.
    #[error("Capability request denied for mod '{mod_id}': {reason}")]
    CapabilityForbidden {
        /// Mod ID.
        mod_id: ModId,
        /// Reason rejected.
        reason: String,
    },

    /// Configuration validation, migration, or isolation error.
    #[error("Configuration error for mod '{mod_id}': {message}")]
    ConfigError {
        /// Mod ID.
        mod_id: ModId,
        /// Sanitized detail.
        message: String,
    },

    /// Mod runtime error or sandbox trap.
    #[error("Runtime error for mod '{mod_id}': {message}")]
    Runtime {
        /// Mod ID.
        mod_id: ModId,
        /// Sanitized error detail.
        message: String,
    },

    /// WASM guest exhausted its per-invocation fuel budget.
    #[error("Execution limit exceeded (out of fuel) for mod '{mod_id}'")]
    OutOfFuel {
        /// Mod ID.
        mod_id: ModId,
    },

    /// Event dispatch error (bounded queue full, recursion limit, invalid subscription).
    #[error("Event error: {0}")]
    EventError(String),

    /// Resource engine integration error.
    #[error("Resource error for mod '{mod_id}': {message}")]
    ResourceError {
        /// Mod ID.
        mod_id: ModId,
        /// Error detail.
        message: String,
    },

    /// Networking compatibility error.
    #[error("Network compatibility error: {0}")]
    NetworkCompatibility(String),

    /// Hot reload refused or failed (previous state preserved when possible).
    #[error("Hot reload failed for mod '{mod_id}': {reason}")]
    HotReloadFailed {
        /// Mod ID.
        mod_id: ModId,
        /// Error reason.
        reason: String,
    },

    /// Configured engine capacity ceiling reached.
    #[error("Mod engine capacity exceeded for '{kind}' (limit {limit})")]
    CapacityExceeded {
        /// Resource kind.
        kind: &'static str,
        /// Hard ceiling.
        limit: usize,
    },

    /// Filesystem I/O error with sanitized context.
    #[error("I/O error during {context} ({}): {source}", path.display())]
    Io {
        /// Operation description.
        context: &'static str,
        /// Path context (never exported in redacted diagnostics).
        path: PathBuf,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },

    /// Engine is shut down or not initialized.
    #[error("Mod engine is not active")]
    NotActive,
}

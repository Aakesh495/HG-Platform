//! Structured error types for the HG Resource Engine.

use thiserror::Error;

use crate::identity::{AssetId, ResourceKind};

/// Result alias for HG Resource Engine operations.
pub type ResourceResult<T> = Result<T, ResourceError>;

/// Structured errors returned by HG Resource Engine APIs.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ResourceError {
    /// Handle failed slot, generation, or type validation.
    #[error("Stale or invalid resource handle ({reason})")]
    StaleHandle {
        /// Diagnostic detail without leaking private paths.
        reason: &'static str,
    },

    /// Requested resource ID does not exist in the registry.
    #[error("Resource {0} not found")]
    NotFound(AssetId),

    /// Resource already exists under the same logical ID.
    #[error("Resource {0} is already registered")]
    AlreadyRegistered(AssetId),

    /// Resource payload type does not match requested concrete type `T`.
    #[error("Resource type mismatch for {asset_id}: expected '{expected}', found '{actual}'")]
    TypeMismatch {
        /// Asset identifier.
        asset_id: AssetId,
        /// Expected type name.
        expected: &'static str,
        /// Stored type name.
        actual: &'static str,
    },

    /// Attempted to unload or evict a resource that still has active pin references.
    #[error("Resource {asset_id} is still pinned ({ref_count} active references)")]
    ResourcePinned {
        /// Asset identifier.
        asset_id: AssetId,
        /// Current active reference count.
        ref_count: usize,
    },

    /// Logical path was empty, absolute, contained traversal, or escaped the confined root.
    #[error("Invalid or unsafe resource path: {0}")]
    UnsafePath(String),

    /// Underlying filesystem or I/O operation failed.
    #[error("Resource I/O error: {0}")]
    Io(String),

    /// File size exceeded configured safety ceiling.
    #[error("Resource {size_bytes} bytes exceeds maximum allowed size {max_bytes} bytes")]
    FileTooLarge {
        /// Actual byte size.
        size_bytes: u64,
        /// Configured hard ceiling.
        max_bytes: u64,
    },

    /// No registered loader handles this resource kind/extension.
    #[error("Unsupported resource format for kind {kind:?} (extension: '{extension}')")]
    UnsupportedFormat {
        /// Resource category.
        kind: ResourceKind,
        /// Lowercased extension without leading dot.
        extension: String,
    },

    /// Decoder or validator rejected malformed or corrupted content.
    #[error("Resource decode/validation failed for {asset_id}: {message}")]
    DecodeFailed {
        /// Asset identifier.
        asset_id: AssetId,
        /// Sanitized error detail.
        message: String,
    },

    /// Missing dependency detected during validation.
    #[error("Resource {asset_id} depends on missing resource {missing}")]
    MissingDependency {
        /// Dependent asset.
        asset_id: AssetId,
        /// Missing target asset.
        missing: AssetId,
    },

    /// Circular dependency detected in the resource dependency graph.
    #[error("Circular resource dependency detected: {0}")]
    CircularDependency(String),

    /// Dependency traversal exceeded configured recursion bound.
    #[error("Dependency traversal depth exceeded limit {0}")]
    DependencyDepthExceeded(usize),

    /// CPU memory budget would be exceeded and eviction could not free enough unpinned bytes.
    #[error("Resource memory budget exceeded: requested {requested_bytes} bytes, used {used_bytes}/{budget_bytes}")]
    BudgetExceeded {
        /// Requested bytes.
        requested_bytes: u64,
        /// Current cached bytes.
        used_bytes: u64,
        /// Configured hard byte limit.
        budget_bytes: u64,
    },

    /// Async task queue or in-flight request table is full.
    #[error("Resource queue capacity exceeded (limit {0})")]
    QueueFull(usize),

    /// Resource operation was cooperatively cancelled.
    #[error("Resource load cancelled for {0}")]
    Cancelled(AssetId),

    /// Attempted to modify or overwrite a protected core resource without authorization.
    #[error("Resource {0} is protected and cannot be modified")]
    ProtectedResource(AssetId),

    /// Attempted to access, overwrite, or remove a resource owned by another namespace/mod.
    #[error("Ownership violation for resource {asset_id} (requester '{requester}')")]
    OwnershipViolation {
        /// Asset identifier.
        asset_id: AssetId,
        /// Requesting owner identifier.
        requester: String,
    },

    /// Resource engine has already shut down.
    #[error("Resource engine is shut down")]
    ShutDown,

    /// Invalid configuration supplied to the resource engine.
    #[error("Invalid resource configuration: {0}")]
    InvalidConfig(String),
}

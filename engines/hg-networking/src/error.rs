//! Structured error types for the HG Networking Engine.

use std::time::Duration;

use thiserror::Error;

use crate::connection::ConnectionId;
use crate::lifecycle::NetworkState;

/// Result alias for HG Networking Engine operations.
pub type NetworkResult<T> = Result<T, NetworkError>;

/// Structured errors returned by HG Networking Engine components.
#[derive(Debug, Error)]
pub enum NetworkError {
    /// Invalid networking configuration field or value.
    #[error("Invalid network configuration for '{field}': {message}")]
    InvalidConfig {
        /// Configuration field name.
        field: &'static str,
        /// Human-readable reason.
        message: String,
    },
    /// Invalid lifecycle transition attempted.
    #[error("Invalid network lifecycle transition from {from:?} to {to:?}")]
    InvalidTransition {
        /// Current state.
        from: NetworkState,
        /// Attempted target state.
        to: NetworkState,
    },
    /// Incoming or outgoing packet failed magic/header/payload validation.
    #[error("Malformed packet: {0}")]
    MalformedPacket(String),
    /// Packet exceeded the configured hard byte cap (rejected before allocation).
    #[error("Packet size {size} exceeds maximum allowed {max_bytes} bytes")]
    PayloadTooLarge {
        /// Declared or actual payload/frame size.
        size: usize,
        /// Configured upper bound.
        max_bytes: usize,
    },
    /// Remote peer advertised an incompatible protocol version.
    #[error("Protocol version mismatch (expected {expected}, got {actual})")]
    VersionMismatch {
        /// Local supported version.
        expected: u16,
        /// Peer version.
        actual: u16,
    },
    /// Server or registry reached its configured `max_connections` cap.
    #[error("Connection limit reached ({limit})")]
    ConnectionLimitReached {
        /// Configured hard cap.
        limit: usize,
    },
    /// Referenced connection ID does not exist or has been removed.
    #[error("Unknown connection {0}")]
    UnknownConnection(ConnectionId),
    /// Bounded queue could not accept another message without blocking.
    #[error("Network queue '{queue}' is full (capacity {capacity})")]
    QueueFull {
        /// Queue name.
        queue: &'static str,
        /// Configured capacity.
        capacity: usize,
    },
    /// Authentication rejected (error message intentionally omits secrets).
    #[error("Authentication failed: {0}")]
    AuthenticationFailed(&'static str),
    /// Network operation exceeded its timeout budget.
    #[error("Network operation timed out after {0:?}")]
    Timeout(Duration),
    /// Peer disconnected or transport stream closed.
    #[error("Connection closed")]
    Disconnected,
    /// Underlying transport error.
    #[error("Transport error: {0}")]
    Transport(String),
    /// Entity ID mapping rejected a stale or cross-world handle.
    #[error("Entity sync error: {0}")]
    Sync(String),
    /// Underlying I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// Runtime is shutting down or stopped.
    #[error("Network runtime is not running (state: {0:?})")]
    NotRunning(NetworkState),
}

//! Structured, secret-redacted diagnostics and performance metrics for HG Networking Engine.

use serde::{Deserialize, Serialize};

use crate::lifecycle::NetworkState;

/// Serializable snapshot of HG Networking Engine health and throughput.
///
/// Intentionally excludes secrets, auth tokens, private keys, and raw payloads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDiagnosticsSnapshot {
    /// Current lifecycle state.
    pub state: NetworkState,
    /// Number of currently tracked active/handshaking connections.
    pub active_connections: usize,
    /// Total failed connection attempts or protocol errors.
    pub connection_failures: u64,
    /// Total bytes sent across transports.
    pub bytes_sent: u64,
    /// Total bytes received across transports.
    pub bytes_received: u64,
    /// Total packets sent.
    pub packets_sent: u64,
    /// Total packets received.
    pub packets_received: u64,
    /// Average smoothed round-trip time (ms) across active connections.
    pub avg_rtt_ms: f64,
    /// Average packet loss ratio (`0.0..=1.0`).
    pub avg_packet_loss_ratio: f64,
    /// Current combined bounded queue depth.
    pub queue_depth: usize,
    /// Last packet encode/decode duration in microseconds.
    pub last_serialization_us: f64,
    /// Currently supervised async task count.
    pub task_count: usize,
    /// Total timeout events observed.
    pub timeout_count: u64,
    /// Total retry attempts recorded.
    pub retry_count: u64,
    /// Estimated total throughput (bytes/sec) since start or last window.
    pub estimated_bandwidth_bps: f64,
    /// Logical memory budget bytes reserved with `hg-core`.
    pub estimated_memory_bytes: u64,
}

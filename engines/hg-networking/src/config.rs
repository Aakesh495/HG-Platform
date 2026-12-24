//! Validated configuration for the HG Networking Engine.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{NetworkError, NetworkResult};

/// Wire protocol version spoken by this build of HG Networking Engine.
pub const PROTOCOL_VERSION: u16 = 1;
/// Default maximum encoded packet size in bytes (`64 KiB`).
pub const DEFAULT_MAX_PACKET_BYTES: usize = 64 * 1024;
/// Absolute upper bound accepted for `max_packet_bytes` (`1 MiB`).
pub const HARD_MAX_PACKET_BYTES: usize = 1024 * 1024;
/// Default maximum simultaneous connections per runtime instance.
pub const DEFAULT_MAX_CONNECTIONS: usize = 64;
/// Default bounded channel depth for inbound/outbound message queues.
pub const DEFAULT_QUEUE_CAPACITY: usize = 512;
/// Default network simulation replication rate (`Hz`).
pub const DEFAULT_TICK_HZ: u32 = 20;
/// Default handshake timeout.
pub const DEFAULT_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
/// Default idle connection timeout.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Default memory budget reservation ceiling for networking queues (`8 MiB`).
pub const DEFAULT_MEMORY_BUDGET_BYTES: u64 = 8 * 1024 * 1024;

/// Central configuration controlling HG Networking Engine limits, timeouts, and rates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkConfig {
    /// Expected protocol version.
    pub protocol_version: u16,
    /// Strict maximum encoded packet size (header + payload) in bytes.
    pub max_packet_bytes: usize,
    /// Maximum concurrent active/handshaking connections.
    pub max_connections: usize,
    /// Bounded inbound event queue capacity.
    pub inbound_queue_capacity: usize,
    /// Bounded outbound command queue capacity.
    pub outbound_queue_capacity: usize,
    /// Handshake completion deadline.
    pub handshake_timeout: Duration,
    /// Idle heartbeat deadline before disconnecting a silent peer.
    pub idle_timeout: Duration,
    /// Fixed network tick rate in Hz (`1..=240`).
    pub tick_hz: u32,
    /// Duplicate detection sliding window size (in sequence numbers, `32..=1024`).
    pub duplicate_window_size: usize,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            max_packet_bytes: DEFAULT_MAX_PACKET_BYTES,
            max_connections: DEFAULT_MAX_CONNECTIONS,
            inbound_queue_capacity: DEFAULT_QUEUE_CAPACITY,
            outbound_queue_capacity: DEFAULT_QUEUE_CAPACITY,
            handshake_timeout: DEFAULT_HANDSHAKE_TIMEOUT,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            tick_hz: DEFAULT_TICK_HZ,
            duplicate_window_size: 128,
        }
    }
}

impl NetworkConfig {
    /// Validates all numeric limits and durations, returning `self` on success.
    pub fn validate(self) -> NetworkResult<Self> {
        if self.protocol_version == 0 {
            return Err(NetworkError::InvalidConfig {
                field: "protocol_version",
                message: "must be >= 1".to_owned(),
            });
        }
        if self.max_packet_bytes < 64 || self.max_packet_bytes > HARD_MAX_PACKET_BYTES {
            return Err(NetworkError::InvalidConfig {
                field: "max_packet_bytes",
                message: format!("must be within 64..={HARD_MAX_PACKET_BYTES}"),
            });
        }
        if self.max_connections == 0 || self.max_connections > 4096 {
            return Err(NetworkError::InvalidConfig {
                field: "max_connections",
                message: "must be within 1..=4096".to_owned(),
            });
        }
        if self.inbound_queue_capacity == 0 || self.inbound_queue_capacity > 65_536 {
            return Err(NetworkError::InvalidConfig {
                field: "inbound_queue_capacity",
                message: "must be within 1..=65536".to_owned(),
            });
        }
        if self.outbound_queue_capacity == 0 || self.outbound_queue_capacity > 65_536 {
            return Err(NetworkError::InvalidConfig {
                field: "outbound_queue_capacity",
                message: "must be within 1..=65536".to_owned(),
            });
        }
        if self.handshake_timeout.is_zero() || self.handshake_timeout > Duration::from_secs(120) {
            return Err(NetworkError::InvalidConfig {
                field: "handshake_timeout",
                message: "must be within (0s, 120s]".to_owned(),
            });
        }
        if self.idle_timeout.is_zero() || self.idle_timeout > Duration::from_secs(600) {
            return Err(NetworkError::InvalidConfig {
                field: "idle_timeout",
                message: "must be within (0s, 600s]".to_owned(),
            });
        }
        if self.tick_hz == 0 || self.tick_hz > 240 {
            return Err(NetworkError::InvalidConfig {
                field: "tick_hz",
                message: "must be within 1..=240".to_owned(),
            });
        }
        if !(32..=1024).contains(&self.duplicate_window_size) {
            return Err(NetworkError::InvalidConfig {
                field: "duplicate_window_size",
                message: "must be within 32..=1024".to_owned(),
            });
        }
        Ok(self)
    }

    /// Returns the fixed duration between network replication ticks.
    pub fn tick_interval(&self) -> Duration {
        Duration::from_secs_f64(1.0 / f64::from(self.tick_hz))
    }
}

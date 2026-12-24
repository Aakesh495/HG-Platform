//! Connection registry, lifecycle tracking, reconnection policy, and constant-time auth.

use std::collections::HashMap;
use std::fmt;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use ring::hmac;
use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

use crate::delivery::{AckTracker, DuplicateWindow, RetryPolicy};
use crate::error::{NetworkError, NetworkResult};

/// Unique monotonically allocated identifier for a network connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ConnectionId(pub u64);

impl fmt::Display for ConnectionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "conn-{}", self.0)
    }
}

/// Lifecycle state of an individual peer connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    /// Transport accepted; awaiting protocol handshake.
    Handshaking,
    /// Handshake complete; awaiting authentication proof.
    Authenticating,
    /// Fully authenticated and active.
    Connected,
    /// Graceful disconnect initiated.
    Disconnecting,
    /// Closed and pending registry removal.
    Closed,
}

/// Redacted summary describing a connection (safe for diagnostics and logs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionSummary {
    /// Connection identifier.
    pub id: ConnectionId,
    /// Peer socket address (if IP-based).
    pub peer: String,
    /// Current state.
    pub state: ConnectionState,
    /// Smoothed RTT in milliseconds.
    pub rtt_ms: f64,
    /// Estimated packet loss ratio (`0.0..=1.0`).
    pub packet_loss_ratio: f64,
    /// Total bytes received.
    pub bytes_received: u64,
    /// Total bytes sent.
    pub bytes_sent: u64,
    /// Total duplicate sequence numbers rejected.
    pub duplicates_rejected: u64,
}

/// Reconnection policy wrapping bounded exponential backoff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconnectPolicy {
    /// Whether automatic reconnect attempts are enabled.
    pub enabled: bool,
    /// Backoff schedule.
    pub retry: RetryPolicy,
}

impl Default for ReconnectPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            retry: RetryPolicy::default(),
        }
    }
}

/// Internal record held per active connection.
pub struct ConnectionEntry {
    /// Unique identifier.
    pub id: ConnectionId,
    /// Remote address label.
    pub peer: String,
    /// Current lifecycle state.
    pub state: ConnectionState,
    /// Time the entry was created.
    pub opened_at: Instant,
    /// Time of most recent valid activity.
    pub last_activity: Instant,
    /// Duplicate detection window.
    pub duplicates: DuplicateWindow,
    /// ACK & RTT tracker.
    pub ack_tracker: AckTracker,
    /// Total received bytes.
    pub bytes_received: u64,
    /// Total sent bytes.
    pub bytes_sent: u64,
}

impl ConnectionEntry {
    /// Builds a redacted [`ConnectionSummary`] safe for logs/telemetry.
    pub fn summary(&self) -> ConnectionSummary {
        ConnectionSummary {
            id: self.id,
            peer: self.peer.clone(),
            state: self.state,
            rtt_ms: self.ack_tracker.rtt_ms(),
            packet_loss_ratio: self.ack_tracker.packet_loss_ratio(),
            bytes_received: self.bytes_received,
            bytes_sent: self.bytes_sent,
            duplicates_rejected: self.duplicates.duplicate_count(),
        }
    }
}

/// Bounded registry owning active peer connections and timeout sweeps.
pub struct ConnectionRegistry {
    next_id: u64,
    max_connections: usize,
    duplicate_window_size: usize,
    entries: HashMap<ConnectionId, ConnectionEntry>,
}

impl ConnectionRegistry {
    /// Creates a new registry enforcing `max_connections`.
    pub fn new(max_connections: usize, duplicate_window_size: usize) -> Self {
        Self {
            next_id: 1,
            max_connections: max_connections.max(1),
            duplicate_window_size,
            entries: HashMap::new(),
        }
    }

    /// Registers a new handshaking connection or rejects when `max_connections` is reached.
    pub fn register(
        &mut self,
        peer: impl Into<String>,
        now: Instant,
    ) -> NetworkResult<ConnectionId> {
        if self.entries.len() >= self.max_connections {
            return Err(NetworkError::ConnectionLimitReached {
                limit: self.max_connections,
            });
        }
        let id = ConnectionId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        self.entries.insert(
            id,
            ConnectionEntry {
                id,
                peer: peer.into(),
                state: ConnectionState::Handshaking,
                opened_at: now,
                last_activity: now,
                duplicates: DuplicateWindow::new(self.duplicate_window_size),
                ack_tracker: AckTracker::new(256),
                bytes_received: 0,
                bytes_sent: 0,
            },
        );
        Ok(id)
    }

    /// Convenience helper registering a socket address.
    pub fn register_addr(&mut self, addr: SocketAddr, now: Instant) -> NetworkResult<ConnectionId> {
        self.register(addr.to_string(), now)
    }

    /// Looks up a connection immutably.
    pub fn get(&self, id: ConnectionId) -> Option<&ConnectionEntry> {
        self.entries.get(&id)
    }

    /// Looks up a connection mutably.
    pub fn get_mut(&mut self, id: ConnectionId) -> Option<&mut ConnectionEntry> {
        self.entries.get_mut(&id)
    }

    /// Marks an existing connection as `state`, updating `last_activity`.
    pub fn set_state(
        &mut self,
        id: ConnectionId,
        state: ConnectionState,
        now: Instant,
    ) -> NetworkResult<()> {
        let entry = self
            .entries
            .get_mut(&id)
            .ok_or(NetworkError::UnknownConnection(id))?;
        entry.state = state;
        entry.last_activity = now;
        Ok(())
    }

    /// Removes a connection cleanly (graceful or unexpected disconnect).
    pub fn remove(&mut self, id: ConnectionId) -> Option<ConnectionEntry> {
        self.entries.remove(&id)
    }

    /// Removes connections that exceeded `handshake_timeout` or `idle_timeout`.
    /// Returns the removed connection IDs.
    pub fn sweep_timeouts(
        &mut self,
        now: Instant,
        handshake_timeout: Duration,
        idle_timeout: Duration,
    ) -> Vec<ConnectionId> {
        let mut expired = Vec::new();
        for (&id, entry) in &self.entries {
            let timed_out = match entry.state {
                ConnectionState::Handshaking | ConnectionState::Authenticating => {
                    now.saturating_duration_since(entry.opened_at) > handshake_timeout
                }
                ConnectionState::Connected | ConnectionState::Disconnecting => {
                    now.saturating_duration_since(entry.last_activity) > idle_timeout
                }
                ConnectionState::Closed => true,
            };
            if timed_out {
                expired.push(id);
            }
        }
        for id in &expired {
            self.entries.remove(id);
        }
        expired
    }

    /// Number of currently tracked connections.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no connections are tracked.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns redacted summaries of all active connections.
    pub fn summaries(&self) -> Vec<ConnectionSummary> {
        self.entries
            .values()
            .map(ConnectionEntry::summary)
            .collect()
    }

    /// Drops all tracked connections during shutdown.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

/// Pluggable authentication interface evaluated during connection establishment.
///
/// Implementations must never include raw credentials or tokens in error strings or logs.
pub trait Authenticator: Send + Sync {
    /// Generates an authentication proof bound to a server-issued `nonce`.
    fn create_proof(&self, nonce: &[u8]) -> Vec<u8>;
    /// Verifies a peer's `proof` against `nonce` in constant time.
    fn verify_proof(&self, nonce: &[u8], proof: &[u8]) -> NetworkResult<()>;
}

/// HMAC-SHA256 challenge-response authenticator backed by `ring::hmac` and `subtle::ConstantTimeEq`.
///
/// `Debug` is intentionally redacted so secret key material is never printed.
pub struct HmacAuthenticator {
    key: hmac::Key,
}

impl fmt::Debug for HmacAuthenticator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HmacAuthenticator")
            .field("key", &"<redacted>")
            .finish()
    }
}

impl HmacAuthenticator {
    /// Creates an authenticator from a pre-shared secret (must be at least `16` bytes).
    pub fn new(secret: &[u8]) -> NetworkResult<Self> {
        if secret.len() < 16 {
            return Err(NetworkError::InvalidConfig {
                field: "auth_secret",
                message: "secret must be at least 16 bytes".to_owned(),
            });
        }
        Ok(Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, secret),
        })
    }
}

impl Authenticator for HmacAuthenticator {
    fn create_proof(&self, nonce: &[u8]) -> Vec<u8> {
        hmac::sign(&self.key, nonce).as_ref().to_vec()
    }

    fn verify_proof(&self, nonce: &[u8], proof: &[u8]) -> NetworkResult<()> {
        let expected = hmac::sign(&self.key, nonce);
        if bool::from(expected.as_ref().ct_eq(proof)) {
            Ok(())
        } else {
            Err(NetworkError::AuthenticationFailed("invalid auth proof"))
        }
    }
}

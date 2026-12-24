//! # `hg-networking` — HG Networking Engine
//!
//! Safe (`#![forbid(unsafe_code)]`), `LGPL-3.0-or-later` modular networking engine for the
//! HG Platform providing:
//! - Explicit lifecycle (`Uninitialized → Initializing → Running → Draining → Stopped`).
//! - Versioned big-endian packet framing (`HGNT`) with strict pre-allocation byte caps.
//! - Delivery modes (`ReliableOrdered`, `ReliableUnordered`, `Unreliable`), sliding duplicate
//!   window, 32-bit ACK bitfield, EWMA RTT estimator, and bounded retry backoff.
//! - Connection registry with hard caps, timeout sweeps, and constant-time HMAC-SHA256 auth
//!   (`ring` + `subtle`) with redacted diagnostics.
//! - Transports: deterministic fault-injecting loopback, async `tokio` TCP/UDP (unencrypted/LAN),
//!   and optional TLS 1.3 QUIC (`--features quinn-quic`, `quinn` + `rustls`/`ring`).
//! - Multiplayer synchronization primitives (`EntityIdMap`, `TransformSnapshot`, `ChunkSyncRef`,
//!   `AssetSyncRef`, `DeltaCodec`, `SnapshotBuffer`, `PredictionHook`, `ReconciliationHook`).
//! - Bounded async runtime (`NetworkRuntime`) and [`NetworkingEngineSubsystem`] mounted into
//!   `hg-core` and `hg-performance`.
//!
//! ## Licensing Boundary
//! Licensed under `LGPL-3.0-or-later`. MIT-licensed launcher crates (`apps/hg-launcher`,
//! `crates/*`, `runtimes/hg-native-client`) must never depend on `hg-networking`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod config;
pub mod connection;
pub mod delivery;
pub mod diagnostics;
pub mod error;
pub mod integration;
pub mod lifecycle;
pub mod protocol;
pub mod runtime;
pub mod sync;
pub mod transport;

pub use config::{
    NetworkConfig, DEFAULT_HANDSHAKE_TIMEOUT, DEFAULT_IDLE_TIMEOUT, DEFAULT_MAX_CONNECTIONS,
    DEFAULT_MAX_PACKET_BYTES, DEFAULT_MEMORY_BUDGET_BYTES, DEFAULT_QUEUE_CAPACITY, DEFAULT_TICK_HZ,
    HARD_MAX_PACKET_BYTES, PROTOCOL_VERSION,
};
pub use connection::{
    Authenticator, ConnectionEntry, ConnectionId, ConnectionRegistry, ConnectionState,
    ConnectionSummary, HmacAuthenticator, ReconnectPolicy,
};
pub use delivery::{AckTracker, DeliveryMode, DuplicateWindow, RetryPolicy};
pub use diagnostics::NetworkDiagnosticsSnapshot;
pub use error::{NetworkError, NetworkResult};
pub use integration::{NetworkingEngineSubsystem, NETWORKING_ENGINE_SUBSYSTEM_ID};
pub use lifecycle::{NetworkLifecycle, NetworkState};
pub use protocol::{
    sanitize_peer_text, MessageType, Packet, PacketHeader, PACKET_HEADER_BYTES, PACKET_MAGIC,
};
pub use runtime::{NetworkCommand, NetworkEvent, NetworkRuntime};
pub use sync::{
    AssetSyncRef, AuthorityRole, ChunkSyncRef, DeltaCodec, EntityIdMap, EntitySnapshot,
    NetEntityId, NetworkTick, PredictionHook, ReconciliationHook, SnapshotBuffer,
    SnapshotDeltaCodec, TransformDelta, TransformSnapshot,
};
#[cfg(feature = "quinn-quic")]
pub use transport::quic;
pub use transport::{
    connect_tcp, read_tcp_packet, write_tcp_packet, FaultConfig, MemoryLoopbackTransport,
    TcpTransportListener, UdpEndpoint,
};

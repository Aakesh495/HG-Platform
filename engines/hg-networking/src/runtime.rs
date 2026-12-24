//! Bounded async networking runtime with explicit task ownership and clean shutdown.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;

use crate::config::NetworkConfig;
use crate::connection::{ConnectionId, ConnectionRegistry, ConnectionState};
use crate::diagnostics::NetworkDiagnosticsSnapshot;
use crate::error::{NetworkError, NetworkResult};
use crate::lifecycle::{NetworkLifecycle, NetworkState};
use crate::protocol::Packet;

/// Inbound event delivered from network tasks to the engine simulation loop.
#[derive(Debug, Clone)]
pub enum NetworkEvent {
    /// New connection registered.
    Connected(ConnectionId),
    /// Validated packet received from `conn`.
    PacketReceived {
        /// Sender connection.
        conn: ConnectionId,
        /// Decoded packet.
        packet: Packet,
    },
    /// Peer disconnected cleanly or timed out.
    Disconnected(ConnectionId),
}

/// Outbound command pushed from the simulation loop to the bounded runtime queue.
#[derive(Debug, Clone)]
pub enum NetworkCommand {
    /// Enqueue a packet for delivery to `conn`.
    SendPacket {
        /// Destination connection.
        conn: ConnectionId,
        /// Encoded-ready packet.
        packet: Packet,
    },
    /// Gracefully disconnect `conn`.
    Disconnect(ConnectionId),
}

#[derive(Default)]
struct RuntimeCounters {
    connection_failures: AtomicU64,
    bytes_sent: AtomicU64,
    bytes_received: AtomicU64,
    packets_sent: AtomicU64,
    packets_received: AtomicU64,
    timeout_count: AtomicU64,
    retry_count: AtomicU64,
    last_serialization_ns: AtomicU64,
}

/// Manages bounded queues, connection registry, supervised async tasks, and graceful shutdown.
///
/// Guarantees:
/// - **Zero** unbounded channels.
/// - **Zero** locks held across `.await`.
/// - Explicit `JoinSet` task ownership capped by `max_connections`.
pub struct NetworkRuntime {
    config: NetworkConfig,
    lifecycle: NetworkLifecycle,
    started_at: Instant,
    registry: Arc<Mutex<ConnectionRegistry>>,
    counters: Arc<RuntimeCounters>,
    outbound_tx: mpsc::Sender<NetworkCommand>,
    outbound_rx: Option<mpsc::Receiver<NetworkCommand>>,
    inbound_tx: mpsc::Sender<NetworkEvent>,
    inbound_rx: mpsc::Receiver<NetworkEvent>,
    shutdown_tx: watch::Sender<bool>,
    shutdown_rx: watch::Receiver<bool>,
    tasks: JoinSet<()>,
}

impl NetworkRuntime {
    /// Validates `config` and constructs a new bounded runtime in [`NetworkState::Uninitialized`].
    pub fn new(config: NetworkConfig) -> NetworkResult<Self> {
        let cfg = config.validate()?;
        let (outbound_tx, outbound_rx) = mpsc::channel(cfg.outbound_queue_capacity);
        let (inbound_tx, inbound_rx) = mpsc::channel(cfg.inbound_queue_capacity);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let registry = Arc::new(Mutex::new(ConnectionRegistry::new(
            cfg.max_connections,
            cfg.duplicate_window_size,
        )));
        Ok(Self {
            config: cfg,
            lifecycle: NetworkLifecycle::new(),
            started_at: Instant::now(),
            registry,
            counters: Arc::new(RuntimeCounters::default()),
            outbound_tx,
            outbound_rx: Some(outbound_rx),
            inbound_tx,
            inbound_rx,
            shutdown_tx,
            shutdown_rx,
            tasks: JoinSet::new(),
        })
    }

    /// Returns the validated configuration.
    pub const fn config(&self) -> &NetworkConfig {
        &self.config
    }

    /// Current lifecycle state.
    pub const fn state(&self) -> NetworkState {
        self.lifecycle.state()
    }

    /// Transitions `Uninitialized/Stopped → Initializing → Running`.
    pub fn start(&mut self) -> NetworkResult<()> {
        self.lifecycle.transition_to(NetworkState::Initializing)?;
        let _ = self.shutdown_tx.send(false);
        self.started_at = Instant::now();
        self.lifecycle.transition_to(NetworkState::Running)?;
        Ok(())
    }

    /// Takes ownership of the outbound command receiver (for attaching a transport pump task).
    pub fn take_outbound_receiver(&mut self) -> Option<mpsc::Receiver<NetworkCommand>> {
        self.outbound_rx.take()
    }

    /// Returns a clone of the bounded inbound event sender (for supervised tasks).
    pub fn inbound_sender(&self) -> mpsc::Sender<NetworkEvent> {
        self.inbound_tx.clone()
    }

    /// Returns a cooperative shutdown watcher clone for spawned I/O tasks.
    pub fn shutdown_watcher(&self) -> watch::Receiver<bool> {
        self.shutdown_rx.clone()
    }

    /// Registers a peer connection, enforcing `max_connections`.
    pub fn register_peer(&self, peer: impl Into<String>) -> NetworkResult<ConnectionId> {
        if !self.lifecycle.is_running() {
            return Err(NetworkError::NotRunning(self.lifecycle.state()));
        }
        let mut reg = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        match reg.register(peer, Instant::now()) {
            Ok(id) => Ok(id),
            Err(e) => {
                self.counters
                    .connection_failures
                    .fetch_add(1, Ordering::Relaxed);
                Err(e)
            }
        }
    }

    /// Updates a connection's state (e.g., to [`ConnectionState::Connected`]).
    pub fn set_peer_state(&self, id: ConnectionId, state: ConnectionState) -> NetworkResult<()> {
        let mut reg = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        reg.set_state(id, state, Instant::now())
    }

    /// Removes a peer connection cleanly.
    pub fn remove_peer(&self, id: ConnectionId) {
        let mut reg = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        let _ = reg.remove(id);
    }

    /// Enqueues an outbound command without blocking (explicit backpressure).
    pub fn try_send(&self, cmd: NetworkCommand) -> NetworkResult<()> {
        if !self.lifecycle.is_running() {
            return Err(NetworkError::NotRunning(self.lifecycle.state()));
        }
        if let NetworkCommand::SendPacket { ref packet, .. } = cmd {
            self.counters.packets_sent.fetch_add(1, Ordering::Relaxed);
            self.counters
                .bytes_sent
                .fetch_add(packet.payload.len() as u64, Ordering::Relaxed);
        }
        self.outbound_tx
            .try_send(cmd)
            .map_err(|_| NetworkError::QueueFull {
                queue: "outbound",
                capacity: self.config.outbound_queue_capacity,
            })
    }

    /// Records inbound packet telemetry and attempts bounded delivery to the simulation loop.
    pub fn record_and_emit_inbound(&self, event: NetworkEvent) -> NetworkResult<()> {
        if let NetworkEvent::PacketReceived { ref packet, .. } = event {
            self.counters
                .packets_received
                .fetch_add(1, Ordering::Relaxed);
            self.counters
                .bytes_received
                .fetch_add(packet.payload.len() as u64, Ordering::Relaxed);
        }
        self.inbound_tx
            .try_send(event)
            .map_err(|_| NetworkError::QueueFull {
                queue: "inbound",
                capacity: self.config.inbound_queue_capacity,
            })
    }

    /// Drains all currently queued inbound events without blocking.
    pub fn poll_events(&mut self, out: &mut Vec<NetworkEvent>) -> usize {
        let mut count = 0usize;
        while let Ok(ev) = self.inbound_rx.try_recv() {
            out.push(ev);
            count += 1;
        }
        count
    }

    /// Spawns a bounded background task supervised by this runtime's `JoinSet`.
    /// Rejects if active tasks exceed `max_connections + 4` control slots.
    pub fn spawn_supervised<F>(&mut self, future: F) -> NetworkResult<()>
    where
        F: std::future::Future<Output = ()> + Send + 'static,
    {
        let cap = self.config.max_connections.saturating_add(4);
        if self.tasks.len() >= cap {
            return Err(NetworkError::ConnectionLimitReached { limit: cap });
        }
        self.tasks.spawn(future);
        Ok(())
    }

    /// Sweeps expired handshaking/idle connections and increments timeout metrics.
    pub fn sweep_timeouts(&self, now: Instant) -> Vec<ConnectionId> {
        let expired = {
            let mut reg = self.registry.lock().unwrap_or_else(|e| e.into_inner());
            reg.sweep_timeouts(now, self.config.handshake_timeout, self.config.idle_timeout)
        };
        if !expired.is_empty() {
            self.counters
                .timeout_count
                .fetch_add(expired.len() as u64, Ordering::Relaxed);
        }
        expired
    }

    /// Records a retry attempt metric.
    pub fn record_retry(&self) {
        self.counters.retry_count.fetch_add(1, Ordering::Relaxed);
    }

    /// Records a connection/protocol failure metric.
    pub fn record_failure(&self) {
        self.counters
            .connection_failures
            .fetch_add(1, Ordering::Relaxed);
    }

    /// Records the most recent encode/decode duration.
    pub fn record_serialization_duration(&self, elapsed: Duration) {
        self.counters
            .last_serialization_ns
            .store(elapsed.as_nanos() as u64, Ordering::Relaxed);
    }

    /// Initiates cooperative `Running → Draining → Stopped` teardown and joins supervised tasks.
    pub async fn shutdown(&mut self, drain_timeout: Duration) {
        if self.lifecycle.state() == NetworkState::Running {
            let _ = self.lifecycle.transition_to(NetworkState::Draining);
        }
        let _ = self.shutdown_tx.send(true);
        let join_all = async { while self.tasks.join_next().await.is_some() {} };
        if tokio::time::timeout(drain_timeout, join_all).await.is_err() {
            self.tasks.abort_all();
            self.counters.timeout_count.fetch_add(1, Ordering::Relaxed);
        }
        {
            let mut reg = self.registry.lock().unwrap_or_else(|e| e.into_inner());
            reg.clear();
        }
        self.lifecycle.force_stopped();
    }

    /// Synchronous best-effort cancellation/cleanup (used by `Drop` and headless subsystem teardown).
    pub fn shutdown_immediate(&mut self) {
        let _ = self.shutdown_tx.send(true);
        self.tasks.abort_all();
        {
            let mut reg = self.registry.lock().unwrap_or_else(|e| e.into_inner());
            reg.clear();
        }
        self.lifecycle.force_stopped();
    }

    /// Estimates logical memory footprint held by bounded queues and registry entries.
    pub fn estimated_memory_bytes(&self) -> u64 {
        let active = {
            let reg = self.registry.lock().unwrap_or_else(|e| e.into_inner());
            reg.len()
        };
        let queue_bytes =
            (self.config.inbound_queue_capacity + self.config.outbound_queue_capacity) * 128;
        let conn_bytes = active * 512;
        (queue_bytes + conn_bytes) as u64
    }

    /// Captures a redacted [`NetworkDiagnosticsSnapshot`].
    pub fn diagnostics_snapshot(&self) -> NetworkDiagnosticsSnapshot {
        let (active_connections, avg_rtt_ms, avg_packet_loss_ratio) = {
            let reg = self.registry.lock().unwrap_or_else(|e| e.into_inner());
            let summaries = reg.summaries();
            let count = summaries.len();
            if count == 0 {
                (0, 0.0, 0.0)
            } else {
                let rtt_sum: f64 = summaries.iter().map(|s| s.rtt_ms).sum();
                let loss_sum: f64 = summaries.iter().map(|s| s.packet_loss_ratio).sum();
                (count, rtt_sum / count as f64, loss_sum / count as f64)
            }
        };
        let bytes_sent = self.counters.bytes_sent.load(Ordering::Relaxed);
        let bytes_received = self.counters.bytes_received.load(Ordering::Relaxed);
        let elapsed_secs = self.started_at.elapsed().as_secs_f64().max(0.001);
        let outbound_depth = self
            .config
            .outbound_queue_capacity
            .saturating_sub(self.outbound_tx.capacity());
        let inbound_depth = self
            .config
            .inbound_queue_capacity
            .saturating_sub(self.inbound_tx.capacity());
        NetworkDiagnosticsSnapshot {
            state: self.lifecycle.state(),
            active_connections,
            connection_failures: self.counters.connection_failures.load(Ordering::Relaxed),
            bytes_sent,
            bytes_received,
            packets_sent: self.counters.packets_sent.load(Ordering::Relaxed),
            packets_received: self.counters.packets_received.load(Ordering::Relaxed),
            avg_rtt_ms,
            avg_packet_loss_ratio,
            queue_depth: outbound_depth + inbound_depth,
            last_serialization_us: self.counters.last_serialization_ns.load(Ordering::Relaxed)
                as f64
                / 1000.0,
            task_count: self.tasks.len(),
            timeout_count: self.counters.timeout_count.load(Ordering::Relaxed),
            retry_count: self.counters.retry_count.load(Ordering::Relaxed),
            estimated_bandwidth_bps: (bytes_sent + bytes_received) as f64 / elapsed_secs,
            estimated_memory_bytes: self.estimated_memory_bytes(),
        }
    }
}

impl Drop for NetworkRuntime {
    fn drop(&mut self) {
        self.shutdown_immediate();
    }
}

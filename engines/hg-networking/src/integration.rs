//! `hg-core::Subsystem` integration for the HG Networking Engine.

use std::any::Any;
use std::time::{Duration, Instant};

use hg_core::{
    EngineError, EngineResult, Subsystem, SubsystemContext, SubsystemDescriptor, SubsystemId,
};
use hg_performance::Gauge;

use crate::config::NetworkConfig;
use crate::diagnostics::NetworkDiagnosticsSnapshot;
use crate::error::NetworkResult;
use crate::lifecycle::NetworkState;
use crate::runtime::NetworkRuntime;
use crate::sync::NetworkTick;

/// Stable [`SubsystemId`] used when mounting [`NetworkingEngineSubsystem`] into `hg-core::Engine`.
pub const NETWORKING_ENGINE_SUBSYSTEM_ID: SubsystemId = SubsystemId::new("hg_networking_engine");

struct NetworkPerfGauges {
    active_connections: Gauge,
    connection_failures: Gauge,
    bytes_sent: Gauge,
    bytes_received: Gauge,
    packets_sent: Gauge,
    packets_received: Gauge,
    avg_rtt_ms: Gauge,
    queue_depth: Gauge,
    timeout_count: Gauge,
    estimated_bandwidth_bps: Gauge,
}

/// Managed `hg-core::Subsystem` wrapping [`NetworkRuntime`] and [`NetworkTick`].
pub struct NetworkingEngineSubsystem {
    runtime: NetworkRuntime,
    ticker: NetworkTick,
    reserved_bytes: u64,
    perf_gauges: Option<NetworkPerfGauges>,
}

impl NetworkingEngineSubsystem {
    /// Creates a new subsystem with validated `config`.
    pub fn new(config: NetworkConfig) -> NetworkResult<Self> {
        let tick_hz = config.tick_hz;
        let runtime = NetworkRuntime::new(config)?;
        Ok(Self {
            runtime,
            ticker: NetworkTick::new(tick_hz),
            reserved_bytes: 0,
            perf_gauges: None,
        })
    }

    /// Immutable access to the underlying [`NetworkRuntime`].
    pub const fn runtime(&self) -> &NetworkRuntime {
        &self.runtime
    }

    /// Mutable access to the underlying [`NetworkRuntime`].
    pub fn runtime_mut(&mut self) -> &mut NetworkRuntime {
        &mut self.runtime
    }

    /// Latest emitted fixed network tick counter.
    pub const fn current_tick(&self) -> u64 {
        self.ticker.current_tick()
    }

    /// Captures a redacted [`NetworkDiagnosticsSnapshot`].
    pub fn diagnostics_snapshot(&self) -> NetworkDiagnosticsSnapshot {
        self.runtime.diagnostics_snapshot()
    }

    fn sync_gauges(&mut self, ctx: &mut SubsystemContext<'_>) {
        if self.perf_gauges.is_none() {
            if let Some(diag) = ctx.diagnostics.as_deref() {
                let reg = diag.registry();
                self.perf_gauges = Some(NetworkPerfGauges {
                    active_connections: reg.gauge("hg.network.active_connections", &[]),
                    connection_failures: reg.gauge("hg.network.connection_failures", &[]),
                    bytes_sent: reg.gauge_with_unit("hg.network.bytes_sent", &[], "bytes"),
                    bytes_received: reg.gauge_with_unit("hg.network.bytes_received", &[], "bytes"),
                    packets_sent: reg.gauge("hg.network.packets_sent", &[]),
                    packets_received: reg.gauge("hg.network.packets_received", &[]),
                    avg_rtt_ms: reg.gauge_with_unit("hg.network.avg_rtt_ms", &[], "ms"),
                    queue_depth: reg.gauge("hg.network.queue_depth", &[]),
                    timeout_count: reg.gauge("hg.network.timeout_count", &[]),
                    estimated_bandwidth_bps: reg.gauge_with_unit(
                        "hg.network.estimated_bandwidth_bps",
                        &[],
                        "B/s",
                    ),
                });
            }
        }
        if let Some(g) = self.perf_gauges.as_ref() {
            let snap = self.runtime.diagnostics_snapshot();
            g.active_connections.set(snap.active_connections as f64);
            g.connection_failures.set(snap.connection_failures as f64);
            g.bytes_sent.set(snap.bytes_sent as f64);
            g.bytes_received.set(snap.bytes_received as f64);
            g.packets_sent.set(snap.packets_sent as f64);
            g.packets_received.set(snap.packets_received as f64);
            g.avg_rtt_ms.set(snap.avg_rtt_ms);
            g.queue_depth.set(snap.queue_depth as f64);
            g.timeout_count.set(snap.timeout_count as f64);
            g.estimated_bandwidth_bps.set(snap.estimated_bandwidth_bps);
        }
    }

    fn refresh_budget(&mut self, ctx: &SubsystemContext<'_>) {
        if let Some(memory) = ctx.memory {
            if self.reserved_bytes > 0 {
                memory.release_raw(NETWORKING_ENGINE_SUBSYSTEM_ID, self.reserved_bytes);
                self.reserved_bytes = 0;
            }
            let bytes = self.runtime.estimated_memory_bytes();
            if bytes > 0
                && memory
                    .try_reserve_raw(NETWORKING_ENGINE_SUBSYSTEM_ID, bytes)
                    .is_ok()
            {
                self.reserved_bytes = bytes;
            }
        }
    }
}

impl Subsystem for NetworkingEngineSubsystem {
    fn descriptor(&self) -> SubsystemDescriptor {
        SubsystemDescriptor {
            id: NETWORKING_ENGINE_SUBSYSTEM_ID,
            dependencies: &[],
            update_priority: 25,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn init(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        if matches!(
            self.runtime.state(),
            NetworkState::Uninitialized | NetworkState::Stopped
        ) {
            self.runtime.start().map_err(|e| EngineError::Failed {
                message: e.to_string(),
            })?;
        }
        self.refresh_budget(ctx);
        self.sync_gauges(ctx);
        Ok(())
    }

    fn fixed_update(&mut self, ctx: &mut SubsystemContext<'_>, dt: Duration) -> EngineResult<()> {
        let _ticks = self.ticker.advance(dt);
        let _expired = self.runtime.sweep_timeouts(Instant::now());
        self.refresh_budget(ctx);
        self.sync_gauges(ctx);
        Ok(())
    }

    fn shutdown(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.runtime.shutdown_immediate();
        if let Some(g) = self.perf_gauges.as_ref() {
            g.active_connections.set(0.0);
            g.queue_depth.set(0.0);
        }
        if let Some(memory) = ctx.memory {
            if self.reserved_bytes > 0 {
                memory.release_raw(NETWORKING_ENGINE_SUBSYSTEM_ID, self.reserved_bytes);
                self.reserved_bytes = 0;
            }
        }
        Ok(())
    }
}

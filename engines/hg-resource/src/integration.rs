//! `hg-core::Subsystem` adapter integrating HG Resource Engine into the native runtime host.

use std::any::Any;
use std::time::Duration;

use hg_core::{EngineResult, Subsystem, SubsystemContext, SubsystemDescriptor, SubsystemId};
use hg_performance::Gauge;

use crate::diagnostics::ResourceDiagnosticsSnapshot;
use crate::registry::ResourceRegistry;
use crate::runtime::AsyncResourceRuntime;

/// Stable [`SubsystemId`] used when mounting [`ResourceEngineSubsystem`] into `hg-core::Engine`.
pub const RESOURCE_ENGINE_SUBSYSTEM_ID: SubsystemId = SubsystemId::new("hg_resource_engine");

struct ResourcePerfGauges {
    total_resources: Gauge,
    loaded_resources: Gauge,
    pending_resources: Gauge,
    cached_bytes: Gauge,
    cache_hit_ratio: Gauge,
    eviction_count: Gauge,
}

/// Managed `hg-core::Subsystem` owning a [`ResourceRegistry`] and optional [`AsyncResourceRuntime`].
pub struct ResourceEngineSubsystem {
    registry: ResourceRegistry,
    async_runtime: Option<AsyncResourceRuntime>,
    reserved_bytes: u64,
    perf_gauges: Option<ResourcePerfGauges>,
}

impl ResourceEngineSubsystem {
    /// Creates a new subsystem owning `registry` and an optional async loader.
    pub fn new(registry: ResourceRegistry, async_runtime: Option<AsyncResourceRuntime>) -> Self {
        Self {
            registry,
            async_runtime,
            reserved_bytes: 0,
            perf_gauges: None,
        }
    }

    /// Returns immutable access to the owned [`ResourceRegistry`].
    pub fn registry(&self) -> &ResourceRegistry {
        &self.registry
    }

    /// Returns mutable access to the owned [`ResourceRegistry`].
    pub fn registry_mut(&mut self) -> &mut ResourceRegistry {
        &mut self.registry
    }

    /// Returns mutable access to the optional [`AsyncResourceRuntime`].
    pub fn async_runtime_mut(&mut self) -> Option<&mut AsyncResourceRuntime> {
        self.async_runtime.as_mut()
    }

    /// Captures a serializable [`ResourceDiagnosticsSnapshot`].
    pub fn diagnostics_snapshot(&self) -> ResourceDiagnosticsSnapshot {
        let pending = self
            .async_runtime
            .as_ref()
            .map_or(0, AsyncResourceRuntime::pending_count);
        self.registry.diagnostics_snapshot(pending)
    }

    fn sync_gauges(&mut self, ctx: &mut SubsystemContext<'_>) {
        if self.perf_gauges.is_none() {
            if let Some(diag) = ctx.diagnostics.as_deref() {
                let reg = diag.registry();
                self.perf_gauges = Some(ResourcePerfGauges {
                    total_resources: reg.gauge("hg.resource.total_resources", &[]),
                    loaded_resources: reg.gauge("hg.resource.loaded_resources", &[]),
                    pending_resources: reg.gauge("hg.resource.pending_resources", &[]),
                    cached_bytes: reg.gauge_with_unit("hg.resource.cached_bytes", &[], "bytes"),
                    cache_hit_ratio: reg.gauge("hg.resource.cache_hit_ratio", &[]),
                    eviction_count: reg.gauge("hg.resource.eviction_count", &[]),
                });
            }
        }
        if let Some(g) = self.perf_gauges.as_ref() {
            let snap = self.diagnostics_snapshot();
            g.total_resources.set(snap.total_resources as f64);
            g.loaded_resources.set(snap.loaded_resources as f64);
            g.pending_resources.set(snap.pending_resources as f64);
            g.cached_bytes.set(snap.cached_bytes as f64);
            g.cache_hit_ratio.set(snap.cache_hit_ratio);
            g.eviction_count.set(snap.eviction_count as f64);
        }
    }

    fn refresh_budget(&mut self, ctx: &SubsystemContext<'_>) {
        if let Some(memory) = ctx.memory {
            if self.reserved_bytes > 0 {
                memory.release_raw(RESOURCE_ENGINE_SUBSYSTEM_ID, self.reserved_bytes);
                self.reserved_bytes = 0;
            }
            let bytes = self.registry.cache_stats().used_bytes;
            if bytes > 0
                && memory
                    .try_reserve_raw(RESOURCE_ENGINE_SUBSYSTEM_ID, bytes)
                    .is_ok()
            {
                self.reserved_bytes = bytes;
            }
        }
    }
}

impl Subsystem for ResourceEngineSubsystem {
    fn descriptor(&self) -> SubsystemDescriptor {
        SubsystemDescriptor {
            id: RESOURCE_ENGINE_SUBSYSTEM_ID,
            dependencies: &[],
            update_priority: 5,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn init(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.refresh_budget(ctx);
        self.sync_gauges(ctx);
        Ok(())
    }

    fn fixed_update(&mut self, ctx: &mut SubsystemContext<'_>, _dt: Duration) -> EngineResult<()> {
        self.refresh_budget(ctx);
        self.sync_gauges(ctx);
        Ok(())
    }

    fn shutdown(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        if let Some(rt) = self.async_runtime.as_mut() {
            rt.cancel_all();
            let _ = rt.drain_completed();
        }
        self.registry.shutdown();
        if let Some(g) = self.perf_gauges.as_ref() {
            g.total_resources.set(0.0);
            g.loaded_resources.set(0.0);
            g.pending_resources.set(0.0);
            g.cached_bytes.set(0.0);
            g.cache_hit_ratio.set(0.0);
            g.eviction_count.set(0.0);
        }
        if let Some(memory) = ctx.memory {
            if self.reserved_bytes > 0 {
                memory.release_raw(RESOURCE_ENGINE_SUBSYSTEM_ID, self.reserved_bytes);
                self.reserved_bytes = 0;
            }
        }
        Ok(())
    }
}

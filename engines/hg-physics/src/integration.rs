//! Stable integration ports for HG Core (`Subsystem`), HG World (future), and diagnostics.

use std::any::Any;
use std::time::Duration;

use hg_core::{
    EngineError, EngineResult, Subsystem, SubsystemContext, SubsystemDescriptor, SubsystemId,
};
use hg_performance::Gauge;

use crate::body::PhysicsWorldId;
use crate::diagnostics::PhysicsDiagnosticsSnapshot;
use crate::error::PhysicsResult;
use crate::world::PhysicsWorld;

/// Stable [`SubsystemId`] used when mounting [`PhysicsEngineSubsystem`] inside `hg-core::Engine`.
pub const PHYSICS_ENGINE_SUBSYSTEM_ID: SubsystemId = SubsystemId::new("hg_physics_engine");

/// Integration port allowing a future HG World Engine to synchronize world transforms and lifecycle
/// with [`PhysicsWorld`] without introducing circular crate dependencies.
pub trait PhysicsWorldHook: Send + 'static {
    /// World identifier bound to this hook.
    fn world_id(&self) -> PhysicsWorldId;
    /// Called after the physics world initializes.
    fn on_physics_initialized(&mut self, _world: &PhysicsWorld) -> PhysicsResult<()> {
        Ok(())
    }
    /// Called after each fixed simulation step with elapsed fixed `dt_secs`.
    fn on_physics_stepped(&mut self, _world: &PhysicsWorld, _dt_secs: f64) -> PhysicsResult<()> {
        Ok(())
    }
    /// Called immediately before the physics world shuts down.
    fn on_physics_closing(&mut self, _world: &PhysicsWorld) {}
}

struct PhysicsPerfGauges {
    body_count: Gauge,
    active_body_count: Gauge,
    contact_count: Gauge,
    last_step_us: Gauge,
    estimated_memory_bytes: Gauge,
}

/// Managed `hg-core::Subsystem` wrapping a [`PhysicsWorld`].
///
/// Reuses `hg-core`'s fixed-timestep `EngineLoop`, `MemoryBudgetManager`, and
/// `EngineDiagnostics::registry()` without introducing global mutable state.
pub struct PhysicsEngineSubsystem {
    world: PhysicsWorld,
    reserved_bytes: u64,
    perf_gauges: Option<PhysicsPerfGauges>,
    world_hook: Option<Box<dyn PhysicsWorldHook>>,
}

impl PhysicsEngineSubsystem {
    /// Creates a new subsystem owning `world`.
    pub fn new(world: PhysicsWorld) -> Self {
        Self {
            world,
            reserved_bytes: 0,
            perf_gauges: None,
            world_hook: None,
        }
    }

    /// Attaches an optional [`PhysicsWorldHook`] adapter.
    pub fn set_world_hook(&mut self, hook: Box<dyn PhysicsWorldHook>) {
        self.world_hook = Some(hook);
    }

    /// Returns an immutable reference to the owned [`PhysicsWorld`].
    pub fn world(&self) -> &PhysicsWorld {
        &self.world
    }

    /// Returns a mutable reference to the owned [`PhysicsWorld`].
    pub fn world_mut(&mut self) -> &mut PhysicsWorld {
        &mut self.world
    }

    /// Captures a serializable [`PhysicsDiagnosticsSnapshot`].
    pub fn diagnostics_snapshot(&self) -> PhysicsDiagnosticsSnapshot {
        self.world.diagnostics_snapshot()
    }

    fn sync_perf_gauges(&mut self, ctx: &mut SubsystemContext<'_>) {
        if self.perf_gauges.is_none() {
            if let Some(diag) = ctx.diagnostics.as_deref() {
                let reg = diag.registry();
                self.perf_gauges = Some(PhysicsPerfGauges {
                    body_count: reg.gauge("hg.physics.body_count", &[]),
                    active_body_count: reg.gauge("hg.physics.active_body_count", &[]),
                    contact_count: reg.gauge("hg.physics.contact_count", &[]),
                    last_step_us: reg.gauge_with_unit("hg.physics.last_step_us", &[], "us"),
                    estimated_memory_bytes: reg.gauge_with_unit(
                        "hg.physics.estimated_memory_bytes",
                        &[],
                        "bytes",
                    ),
                });
            }
        }
        if let Some(g) = self.perf_gauges.as_ref() {
            let snap = self.world.diagnostics_snapshot();
            g.body_count.set(snap.body_count as f64);
            g.active_body_count.set(snap.active_body_count as f64);
            g.contact_count.set(snap.contact_count as f64);
            g.last_step_us.set(snap.last_step_us as f64);
            g.estimated_memory_bytes
                .set(snap.estimated_memory_bytes as f64);
        }
    }

    fn refresh_budget(&mut self, ctx: &SubsystemContext<'_>) {
        if let Some(memory) = ctx.memory {
            if self.reserved_bytes > 0 {
                memory.release_raw(PHYSICS_ENGINE_SUBSYSTEM_ID, self.reserved_bytes);
                self.reserved_bytes = 0;
            }
            let bytes = self.world.estimated_bytes();
            if bytes > 0
                && memory
                    .try_reserve_raw(PHYSICS_ENGINE_SUBSYSTEM_ID, bytes)
                    .is_ok()
            {
                self.reserved_bytes = bytes;
            }
        }
    }
}

impl Subsystem for PhysicsEngineSubsystem {
    fn descriptor(&self) -> SubsystemDescriptor {
        SubsystemDescriptor {
            id: PHYSICS_ENGINE_SUBSYSTEM_ID,
            dependencies: &[],
            update_priority: 10,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn init(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.world.initialize().map_err(|e| EngineError::Failed {
            message: e.to_string(),
        })?;
        if let Some(hook) = self.world_hook.as_mut() {
            hook.on_physics_initialized(&self.world)
                .map_err(|e| EngineError::Failed {
                    message: e.to_string(),
                })?;
        }
        self.refresh_budget(ctx);
        self.sync_perf_gauges(ctx);
        Ok(())
    }

    fn start(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.world.start().map_err(|e| EngineError::Failed {
            message: e.to_string(),
        })
    }

    fn fixed_update(&mut self, ctx: &mut SubsystemContext<'_>, dt: Duration) -> EngineResult<()> {
        let dt_secs = dt.as_secs_f64();
        self.world.step_fixed(dt_secs);
        if let Some(hook) = self.world_hook.as_mut() {
            hook.on_physics_stepped(&self.world, dt_secs)
                .map_err(|e| EngineError::Failed {
                    message: e.to_string(),
                })?;
        }
        self.refresh_budget(ctx);
        self.sync_perf_gauges(ctx);
        Ok(())
    }

    fn pause(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.world.pause().map_err(|e| EngineError::Failed {
            message: e.to_string(),
        })
    }

    fn resume(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.world.resume().map_err(|e| EngineError::Failed {
            message: e.to_string(),
        })
    }

    fn shutdown(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        if let Some(hook) = self.world_hook.as_mut() {
            hook.on_physics_closing(&self.world);
        }
        self.world.shutdown();
        if let Some(g) = self.perf_gauges.as_ref() {
            g.body_count.set(0.0);
            g.active_body_count.set(0.0);
            g.contact_count.set(0.0);
            g.last_step_us.set(0.0);
            g.estimated_memory_bytes.set(0.0);
        }
        if let Some(memory) = ctx.memory {
            if self.reserved_bytes > 0 {
                memory.release_raw(PHYSICS_ENGINE_SUBSYSTEM_ID, self.reserved_bytes);
                self.reserved_bytes = 0;
            }
        }
        Ok(())
    }
}

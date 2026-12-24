//! Stable integration ports for HG Core, HG World (future), and HG Physics (future).

use std::any::Any;
use std::time::Duration;

use hg_core::{
    EngineError, EngineResult, Subsystem, SubsystemContext, SubsystemDescriptor, SubsystemId,
};
use hg_performance::Gauge;
use serde::{Deserialize, Serialize};

use crate::diagnostics::EntityDiagnosticsSnapshot;
use crate::entity::EntityWorldId;
use crate::error::EntityResult;
use crate::system::EntityScheduler;
use crate::world::EntityWorld;

/// Stable [`SubsystemId`] used when mounting [`EntityEngineSubsystem`] inside `hg-core::Engine`.
pub const ENTITY_ENGINE_SUBSYSTEM_ID: SubsystemId = SubsystemId::new("hg_entity_engine");

/// Minimal shared transform component DTO for decoupling HG Entity from future World/Physics engines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityTransform {
    /// World-space X coordinate.
    pub x: f64,
    /// World-space Y coordinate.
    pub y: f64,
    /// World-space Z coordinate.
    pub z: f64,
}

/// Minimal shared velocity component DTO for decoupling HG Entity from future Physics engines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntityVelocity {
    /// Linear velocity X (units/sec).
    pub vx: f64,
    /// Linear velocity Y (units/sec).
    pub vy: f64,
    /// Linear velocity Z (units/sec).
    pub vz: f64,
}

/// Integration port allowing a future HG World Engine to hook into entity world lifecycle
/// without introducing a circular crate dependency.
pub trait WorldContextHook: Send + 'static {
    /// World identifier bound to this hook.
    fn world_id(&self) -> EntityWorldId;
    /// Called after the entity world finishes initialization.
    fn on_world_initialized(&mut self, _world: &EntityWorld) -> EntityResult<()> {
        Ok(())
    }
    /// Called after each deterministic fixed-timestep entity tick.
    fn on_world_ticked(&mut self, _world: &EntityWorld, _dt_secs: f32) -> EntityResult<()> {
        Ok(())
    }
    /// Called before the entity world tears down.
    fn on_world_closing(&mut self, _world: &EntityWorld) {}
}

/// Integration port allowing a future HG Physics Engine to synchronize bodies with entities
/// without making `hg-entity` depend on any concrete physics implementation.
pub trait PhysicsBridge: Send + 'static {
    /// Pushes entity state (e.g., transforms/velocities) into the physics step.
    fn sync_to_physics(&mut self, world: &EntityWorld, dt_secs: f32) -> EntityResult<()>;
    /// Applies physics results back onto entity components.
    fn sync_from_physics(&mut self, world: &mut EntityWorld) -> EntityResult<()>;
}

struct EntityPerfGauges {
    active_entities: Gauge,
    estimated_storage_bytes: Gauge,
    last_tick_us: Gauge,
}

/// Managed `hg-core::Subsystem` wrapping an [`EntityWorld`] and [`EntityScheduler`].
pub struct EntityEngineSubsystem {
    world: EntityWorld,
    scheduler: EntityScheduler,
    reserved_bytes: u64,
    perf_gauges: Option<EntityPerfGauges>,
    physics_bridge: Option<Box<dyn PhysicsBridge>>,
    world_hook: Option<Box<dyn WorldContextHook>>,
}

impl EntityEngineSubsystem {
    /// Creates a new subsystem owning a fresh [`EntityWorld`] and empty [`EntityScheduler`].
    pub fn new(world: EntityWorld, scheduler: EntityScheduler) -> Self {
        Self {
            world,
            scheduler,
            reserved_bytes: 0,
            perf_gauges: None,
            physics_bridge: None,
            world_hook: None,
        }
    }

    /// Attaches an optional [`PhysicsBridge`] adapter.
    pub fn set_physics_bridge(&mut self, bridge: Box<dyn PhysicsBridge>) {
        self.physics_bridge = Some(bridge);
    }

    /// Attaches an optional [`WorldContextHook`] adapter.
    pub fn set_world_hook(&mut self, hook: Box<dyn WorldContextHook>) {
        self.world_hook = Some(hook);
    }

    /// Returns an immutable reference to the owned [`EntityWorld`].
    pub fn world(&self) -> &EntityWorld {
        &self.world
    }

    /// Returns a mutable reference to the owned [`EntityWorld`].
    pub fn world_mut(&mut self) -> &mut EntityWorld {
        &mut self.world
    }

    /// Returns an immutable reference to the owned [`EntityScheduler`].
    pub fn scheduler(&self) -> &EntityScheduler {
        &self.scheduler
    }

    /// Returns a mutable reference to the owned [`EntityScheduler`].
    pub fn scheduler_mut(&mut self) -> &mut EntityScheduler {
        &mut self.scheduler
    }

    /// Captures a structured [`EntityDiagnosticsSnapshot`] for `hg-native` / diagnostics UI.
    pub fn diagnostics_snapshot(&self) -> EntityDiagnosticsSnapshot {
        self.world.diagnostics_snapshot(
            self.scheduler.len(),
            self.scheduler.last_tick_us(),
            self.scheduler.timing_snapshots(),
        )
    }
    fn sync_perf_gauges(&mut self, ctx: &mut SubsystemContext<'_>) {
        if self.perf_gauges.is_none() {
            if let Some(diag) = ctx.diagnostics.as_deref() {
                let reg = diag.registry();
                self.perf_gauges = Some(EntityPerfGauges {
                    active_entities: reg.gauge("hg.entity.active_entities", &[]),
                    estimated_storage_bytes: reg.gauge_with_unit(
                        "hg.entity.estimated_storage_bytes",
                        &[],
                        "bytes",
                    ),
                    last_tick_us: reg.gauge_with_unit("hg.entity.last_tick_us", &[], "us"),
                });
            }
        }
        if let Some(gauges) = self.perf_gauges.as_ref() {
            let snap = self.diagnostics_snapshot();
            gauges.active_entities.set(snap.active_entities as f64);
            gauges
                .estimated_storage_bytes
                .set(snap.estimated_storage_bytes as f64);
            gauges.last_tick_us.set(snap.last_tick_us as f64);
        }
    }
}

impl Subsystem for EntityEngineSubsystem {
    fn descriptor(&self) -> SubsystemDescriptor {
        SubsystemDescriptor {
            id: ENTITY_ENGINE_SUBSYSTEM_ID,
            dependencies: &[],
            update_priority: 20,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn init(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.scheduler
            .init_all(&mut self.world)
            .map_err(|e| EngineError::Failed {
                message: e.to_string(),
            })?;
        if let Some(hook) = self.world_hook.as_mut() {
            hook.on_world_initialized(&self.world)
                .map_err(|e| EngineError::Failed {
                    message: e.to_string(),
                })?;
        }
        if let Some(memory) = ctx.memory {
            let bytes = self.world.estimated_bytes();
            if bytes > 0
                && memory
                    .try_reserve_raw(ENTITY_ENGINE_SUBSYSTEM_ID, bytes)
                    .is_ok()
            {
                self.reserved_bytes = bytes;
            }
        }
        self.sync_perf_gauges(ctx);
        Ok(())
    }

    fn fixed_update(&mut self, ctx: &mut SubsystemContext<'_>, dt: Duration) -> EngineResult<()> {
        let dt_secs = dt.as_secs_f32();
        self.scheduler
            .run_tick(&mut self.world, dt_secs)
            .map_err(|e| EngineError::Failed {
                message: e.to_string(),
            })?;
        if let Some(bridge) = self.physics_bridge.as_mut() {
            bridge
                .sync_to_physics(&self.world, dt_secs)
                .map_err(|e| EngineError::Failed {
                    message: e.to_string(),
                })?;
            bridge
                .sync_from_physics(&mut self.world)
                .map_err(|e| EngineError::Failed {
                    message: e.to_string(),
                })?;
        }
        if let Some(hook) = self.world_hook.as_mut() {
            hook.on_world_ticked(&self.world, dt_secs)
                .map_err(|e| EngineError::Failed {
                    message: e.to_string(),
                })?;
        }
        if let Some(memory) = ctx.memory {
            if self.reserved_bytes > 0 {
                memory.release_raw(ENTITY_ENGINE_SUBSYSTEM_ID, self.reserved_bytes);
                self.reserved_bytes = 0;
            }
            let bytes = self.world.estimated_bytes();
            if bytes > 0
                && memory
                    .try_reserve_raw(ENTITY_ENGINE_SUBSYSTEM_ID, bytes)
                    .is_ok()
            {
                self.reserved_bytes = bytes;
            }
        }
        self.sync_perf_gauges(ctx);
        Ok(())
    }

    fn shutdown(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        if let Some(hook) = self.world_hook.as_mut() {
            hook.on_world_closing(&self.world);
        }
        let errs = self.scheduler.shutdown_all(&mut self.world);
        self.world.close();
        if let Some(gauges) = self.perf_gauges.as_ref() {
            gauges.active_entities.set(0.0);
            gauges.estimated_storage_bytes.set(0.0);
            gauges.last_tick_us.set(0.0);
        }
        if let Some(memory) = ctx.memory {
            if self.reserved_bytes > 0 {
                memory.release_raw(ENTITY_ENGINE_SUBSYSTEM_ID, self.reserved_bytes);
                self.reserved_bytes = 0;
            }
        }
        if let Some(first) = errs.into_iter().next() {
            return Err(EngineError::Failed {
                message: first.to_string(),
            });
        }
        Ok(())
    }
}

# HG Core, World & Entity Integration

Source: [`engines/hg-physics/src/integration.rs`](../../../engines/hg-physics/src/integration.rs)

## `PhysicsEngineSubsystem` (`hg_core::Subsystem`)

- **Subsystem ID:** `PHYSICS_ENGINE_SUBSYSTEM_ID = SubsystemId::new("hg_physics_engine")`
- **Update Priority:** `10` (runs before `hg_entity_engine` priority `20` by default)
- **Lifecycle Mapping:**
  - `init` → `world.initialize()`, `world_hook.on_physics_initialized`, logical `MemoryBudgetManager` reservation, `hg_performance::Gauge` registration & sync
  - `start` → `world.start()`
  - `fixed_update(ctx, dt)` → `world.step_fixed(dt.as_secs_f64())` (reuses `hg-core`'s integer-ns `EngineLoop`), `world_hook.on_physics_stepped`, budget refresh, gauge sync
  - `pause` / `resume` → `world.pause()` / `world.resume()`
  - `shutdown` → `world_hook.on_physics_closing`, `world.shutdown()`, zero gauges, release reserved budget bytes

## `hg-performance` Telemetry Series

Registered once on `ctx.diagnostics.registry()` (no globals, zero lookup overhead on hot ticks):
- `hg.physics.body_count`
- `hg.physics.active_body_count`
- `hg.physics.contact_count`
- `hg.physics.last_step_us` (unit: `us`)
- `hg.physics.estimated_memory_bytes` (unit: `bytes`)

## `PhysicsWorldHook` Port (Future HG World Engine)

```rust
pub trait PhysicsWorldHook: Send + 'static {
    fn world_id(&self) -> PhysicsWorldId;
    fn on_physics_initialized(&mut self, _world: &PhysicsWorld) -> PhysicsResult<()> { Ok(()) }
    fn on_physics_stepped(&mut self, _world: &PhysicsWorld, _dt_secs: f64) -> PhysicsResult<()> { Ok(()) }
    fn on_physics_closing(&mut self, _world: &PhysicsWorld) {}
}
```

## `hg-entity` Integration Verification

`hg-physics` has **zero runtime dependency** on `hg-entity` (avoiding coupling or cycles). An integration test under `[dev-dependencies]` (`mounts_inside_hg_core_engine_and_bridges_hg_entity`) mounts both `PhysicsEngineSubsystem` and `EntityEngineSubsystem` in the same `hg_core::Engine`, adapts `PhysicsWorld` through `hg_entity::PhysicsBridge`, verifies live transform sync under gravity, verifies `MemoryBudgetManager` reservations, verifies `hg.physics.*` gauges, and round-trips `PhysicsDiagnosticsSnapshot` through JSON.

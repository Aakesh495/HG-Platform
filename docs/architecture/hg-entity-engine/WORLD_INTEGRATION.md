# HG Core, World & Physics Integration

Source: [`engines/hg-entity/src/integration.rs`](../../../engines/hg-entity/src/integration.rs)

## Option A Integration Boundary

Because concrete `hg-world` and `hg-physics` crates do not yet exist in the workspace (approved Option A scope), `hg-entity` integrates directly with existing `hg-core` and `hg-performance` crates and exposes trait-based ports so future World and Physics crates can plug in with zero circular dependencies.

## `EntityEngineSubsystem` (`hg_core::Subsystem`)

- **Subsystem ID:** `ENTITY_ENGINE_SUBSYSTEM_ID = SubsystemId::new("hg_entity_engine")`
- **Update Priority:** `20` (no declared subsystem dependencies by default).
- **Shared DTOs:** `EntityTransform { x: f64, y: f64, z: f64 }` and `EntityVelocity { vx: f64, vy: f64, vz: f64 }`, both `Serialize`/`Deserialize` (`camelCase`).

### Lifecycle Mapping

| `hg_core::Subsystem` Hook | Action |
|---|---|
| `init(ctx)` | Runs `scheduler.init_all(&mut world)`, calls `world_hook.on_world_initialized(&world)`, reserves `world.estimated_bytes()` in `ctx.memory` (only stores `reserved_bytes` if `try_reserve_raw` succeeds), registers & updates `hg_performance::Gauge` series on `ctx.diagnostics.registry()`. |
| `fixed_update(ctx, dt)` | Runs `scheduler.run_tick(&mut world, dt.as_secs_f32())`, invokes `physics_bridge.sync_to_physics` and `physics_bridge.sync_from_physics`, calls `world_hook.on_world_ticked`, refreshes logical memory reservation (release previous, reserve updated), updates cached `hg_performance` gauges. |
| `shutdown(ctx)` | Calls `world_hook.on_world_closing`, runs `scheduler.shutdown_all` (reverse order), calls `world.close()`, zeroes performance gauges, releases reserved logical memory bytes, surfaces first shutdown error if any. |

### Performance Telemetry Series (`hg-performance`)

Registered once on `ctx.diagnostics.registry()` (no globals, zero lookup overhead after `init`):
- `hg.entity.active_entities` (gauge)
- `hg.entity.estimated_storage_bytes` (gauge, unit: `bytes`)
- `hg.entity.last_tick_us` (gauge, unit: `us`)

### Memory Accounting Honesty

Reservations in `MemoryBudgetManager` reflect **logical estimated heap bytes** (`EntityAllocator::estimated_bytes()` + `SparseSet::estimated_bytes()`), not OS RSS or allocator overhead. If `ENTITY_ENGINE_SUBSYSTEM_ID` is not registered in `MemoryBudgetManager`, `try_reserve_raw` fails harmlessly and `reserved_bytes` remains `0` so nothing is erroneously released.

## Trait Ports for Future Engines

### `WorldContextHook`
```rust
pub trait WorldContextHook: Send + 'static {
    fn world_id(&self) -> EntityWorldId;
    fn on_world_initialized(&mut self, _world: &EntityWorld) -> EntityResult<()> { Ok(()) }
    fn on_world_ticked(&mut self, _world: &EntityWorld, _dt_secs: f32) -> EntityResult<()> { Ok(()) }
    fn on_world_closing(&mut self, _world: &EntityWorld) {}
}
```

### `PhysicsBridge`
```rust
pub trait PhysicsBridge: Send + 'static {
    fn sync_to_physics(&mut self, world: &EntityWorld, dt_secs: f32) -> EntityResult<()>;
    fn sync_from_physics(&mut self, world: &mut EntityWorld) -> EntityResult<()>;
}
```

Both ports are verified end-to-end inside `engines/hg-entity/tests/entity_engine_tests.rs::mounts_inside_hg_core_engine_with_world_hook_physics_bridge_and_json_diagnostics`, including JSON serialization round-trip of `EntityDiagnosticsSnapshot`, `MemoryBudgetManager` reserve/release verification, and `hg_performance` gauge checks.

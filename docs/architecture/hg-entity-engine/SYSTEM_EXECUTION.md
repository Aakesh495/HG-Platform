# System Execution

Source: [`engines/hg-entity/src/system.rs`](../../../engines/hg-entity/src/system.rs)

## Types

- `EntitySystemId(&'static str)` — copyable, hashable, ordered static system identifier (`Display`, `Serialize`, `Deserialize`).
- `EntitySystemConfig` — `{ enabled: bool, priority: i32 }` (defaults to `enabled: true`, `priority: 0`; lower priority runs earlier when dependencies allow).
- `EntitySystem` trait:
  - `id(&self) -> EntitySystemId`
  - `dependencies(&self) -> &[EntitySystemId]` (default: `&[]`)
  - `init(&mut self, world: &mut EntityWorld) -> EntityResult<()>` (default: `Ok(())`)
  - `run(&mut self, world: &mut EntityWorld, dt_secs: f32) -> EntityResult<()>`
  - `shutdown(&mut self, world: &mut EntityWorld) -> EntityResult<()>` (default: `Ok(())`)

## Deterministic Scheduling

`EntityScheduler` executes systems sequentially in a deterministic topological order computed by Kahn's algorithm:

1. Validates there are no duplicate system IDs (`EntityError::DuplicateSystem`).
2. Validates no system depends on itself (`EntityError::SelfSystemDependency`).
3. Validates every declared dependency is registered (`EntityError::MissingSystemDependency`).
4. Uses a min-heap (`BinaryHeap<Reverse<(priority, id.as_str(), index)>>`) so independent systems always execute in exact ascending `(priority, id)` order regardless of registration order.
5. If fewer than `n` nodes are emitted, runs DFS (`find_cycle_description`) and returns `EntityError::CircularSystemDependency("a -> b -> a")`.

## Lifecycle & Error Semantics

- **`init_all(world)`:** Initializes systems in topological order. If system `k` fails, already-initialized systems `k-1 .. 0` are shut down in reverse order and marked `initialized = false`, returning `EntityError::SystemFailed { phase: "init", .. }`.
- **`run_tick(world, dt_secs)`:** Runs all enabled systems sequentially, records `run_count`, `last_duration_us`, and `max_duration_us` per system, stops immediately on the first error (`phase: "run"`), and automatically calls `world.flush_pending_destroys()` once all enabled systems succeed.
- **`shutdown_all(world)`:** Shuts down all initialized systems in **reverse** topological order, marks each `initialized = false`, and collects all errors (`phase: "shutdown"`) without aborting teardown of remaining systems.
- **`set_enabled(id, bool)` / `is_enabled(id)`:** Runtime enable/disable toggles without re-sorting.

## Diagnostics

`EntityScheduler::timing_snapshots()` exports `Vec<EntitySystemTimingSnapshot>` containing `system_id`, `enabled`, `run_count`, `last_duration_us`, and `max_duration_us`, plus `last_tick_us()` for the full tick including deferred destruction flush.

## Concurrency Roadmap

Parallel system execution is intentionally deferred until an explicit component read/write access-conflict graph is designed and verified. All current execution is deterministic single-threaded sequential scheduling.

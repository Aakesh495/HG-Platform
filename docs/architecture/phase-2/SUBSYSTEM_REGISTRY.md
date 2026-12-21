# Phase 2.0 — Subsystem Registry Design (`hg_core::subsystem`)

## 1. Purpose

Enables modular, typed registration of independent engine subsystems with static dependency declarations, cycle/missing-dependency validation, deterministic initialization and update ordering, and exact reverse-order shutdown.

## 2. Identification & Typing

```rust
/// Stable human-readable identifier plus type tag for safe lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SubsystemId(&'static str);

impl SubsystemId {
    pub const fn new(name: &'static str) -> Self { Self(name) }
    pub const fn as_str(self) -> &'static str { self.0 }
}

pub struct SubsystemDescriptor {
    pub id: SubsystemId,
    pub dependencies: &'static [SubsystemId],
    pub update_priority: i32, // tie-breaker among independent subsystems (lower runs first)
}

pub trait Subsystem: Send + 'static {
    fn descriptor(&self) -> SubsystemDescriptor;

    fn as_any(&self) -> &dyn std::any::Any;
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any;

    fn init(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> { Ok(()) }
    fn start(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> { Ok(()) }
    fn fixed_update(&mut self, ctx: &mut SubsystemContext<'_>, dt: Duration) -> EngineResult<()> { Ok(()) }
    fn frame_update(&mut self, ctx: &mut SubsystemContext<'_>, alpha: f64) -> EngineResult<()> { Ok(()) }
    fn pause(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> { Ok(()) }
    fn resume(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> { Ok(()) }
    fn shutdown(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> { Ok(()) }
}
```

### Typed Lookup Without Downcast Crashes
`SubsystemRegistry` stores subsystems in a flat `Vec<RegisteredSubsystem>` ordered by resolved topological order, paired with `HashMap<TypeId, usize>` and `HashMap<SubsystemId, usize>`:

```rust
impl SubsystemRegistry {
    pub fn register<S: Subsystem>(&mut self, subsystem: S) -> EngineResult<()>;
    pub fn resolve_order(&mut self) -> EngineResult<&[SubsystemId]>;
    pub fn get<S: Subsystem>(&self) -> Option<&S>;
    pub fn get_mut<S: Subsystem>(&mut self) -> Option<&mut S>;
    pub fn get_by_id(&self, id: SubsystemId) -> Option<&dyn Subsystem>;
    pub fn is_registered(&self, id: SubsystemId) -> bool;
}
```

## 3. Dependency Resolution Algorithm

1. **Duplicate check (at `register()`):** Reject duplicate `SubsystemId` or duplicate `TypeId` with `EngineError::DuplicateSubsystem(id)`. Registration is rejected once `EngineState != Created`.
2. **Missing dependency check (at `resolve_order()`):** Every `dep` in `descriptor.dependencies` must exist in the registry; otherwise return `EngineError::MissingDependency { subsystem, dependency }`.
3. **Topological sort (Kahn's algorithm with deterministic tie-breaking):**
   - Maintain `in_degree` per node and a `BinaryHeap` keyed by `Reverse((update_priority, id.as_str()))` (note: Rust's `BinaryHeap` is a max-heap, so both `update_priority` and `id.as_str()` must be wrapped in `Reverse` to pop lower priority and ascending lexicographical ID first).
4. **Circular dependency detection:** If `resolved.len() < total`, extract the remaining cycle path via DFS and return `EngineError::CyclicDependency { cycle: Vec<SubsystemId> }`.

```mermaid
flowchart LR
    cfg["config / diagnostics"] --> mem["memory"]
    mem --> res["resources"]
    cfg --> pool["worker_pool"]
    res --> sim["future: simulation"]
    pool --> sim
    sim --> ren["future: renderer"]
```

- **Init / Start / Update / Resume order:** Forward topological order (`[0, 1, ..., n-1]`).
- **Pause / Shutdown order:** Exact reverse topological order (`[n-1, ..., 1, 0]`).

## 4. Partial-Failure Unwind Contract

If `subsystem[k].init()` returns `Err(e)`:
- Track `initialized_count = k` (only subsystems `0..k` succeeded).
- Immediately call `shutdown()` on `k-1, k-2, ..., 0`, recording any shutdown errors in `EngineError::InitFailed { subsystem, source, cleanup_errors }` (or diagnostic log), and **clear `has_initialized` / `has_started`** on each unwound entry.
- Same invariant holds for `start()` (`started_count`).
- No subsystem's `shutdown()` is called twice (`has_initialized` / `has_started` flags tracked per entry and cleared on teardown, including during subsequent `Engine::shutdown()` after `Failed`).

## 5. `SubsystemContext<'a>`

Avoids global mutable state and prevents aliasing panics by borrowing disjoint engine fields explicitly:

```rust
pub struct SubsystemContext<'a> {
    pub events: &'a EventBus,
    pub workers: &'a WorkerPool,
    pub memory: &'a MemoryBudgetManager,
    pub diagnostics: &'a mut EngineDiagnostics,
    pub tick_index: u64,
}
```

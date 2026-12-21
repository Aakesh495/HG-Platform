# Phase 2.0 — Resource Management Design (`hg_core::resources`)

## 1. Purpose

Provides a foundational, type-safe, generationally indexed resource registry prepared for future assets (textures, meshes, audio clips, shaders, world chunks) — **without** implementing a graphics/audio asset pipeline in Phase 2.

## 2. Generational Handle Model (Safe Reuse, Zero Stale Aliasing)

```rust
/// Strongly typed generational handle preventing both ABA reuse bugs and cross-type confusion.
pub struct ResourceId<T> {
    slot: u32,
    generation: u32,
    _marker: PhantomData<fn() -> T>, // Send + Sync regardless of T
}

impl<T> ResourceId<T> {
    pub fn slot(self) -> u32 { self.slot }
    pub fn generation(self) -> u32 { self.generation }
    pub fn raw(self) -> (u32, u32) { (self.slot, self.generation) }
}
```

### Slot Table Invariants
- Each slot stores `generation: u32` (starts at `1`; `0` reserved as invalid) and `entry: Option<ResourceEntry<T>>`.
- On `remove(id)`:
  - Verify `slot.generation == id.generation` and `slot.entry.is_some()`.
  - Remove the entry, **increment `generation` (checked/wrapping skipping `0`)**, and push `slot` to the free list.
- Any stale `ResourceId<T>` presented after removal fails the generation check cleanly with `None` / `Err(EngineError::InvalidResourceHandle)`.
- **Zero `unsafe` code**; safe `Vec` indexing only.
- **Manual trait impls:** `Clone`, `Copy`, `PartialEq`, `Eq`, `Hash`, and `Debug` are implemented manually for `ResourceId<T>` so no `T: Trait` bounds are leaked onto handle types.

## 3. Resource Lifecycle & Metadata

```mermaid
stateDiagram-v2
    [*] --> Registered : register()
    Registered --> Validated : validate() ok
    Registered --> Failed : validate() err
    Validated --> Active : acquire() / pin
    Active --> Validated : release() (ref_count == 0)
    Validated --> Unloading : remove() (when unpinned)
    Failed --> Unloading : remove()
    Unloading --> [*] : memory budget released + entry dropped
```

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourceState {
    Registered,
    Validated,
    Active,
    Failed,
    Unloading,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceMeta {
    pub key: String,                 // Optional logical key (e.g. "shader/voxel_opaque")
    pub kind: &'static str,          // Resource category label (e.g. "texture", "mesh", "audio")
    pub state: ResourceState,
    pub size_bytes: u64,             // Reported footprint accounted in MemoryBudgetManager
    pub ref_count: u32,              // Active borrow/lease count
    pub created_tick: u64,
    pub last_access_tick: u64,
}

/// Optional validation hook implemented by resource types.
pub trait ResourceValidator<T>: Send + Sync {
    fn validate(&self, value: &T, meta: &ResourceMeta) -> Result<(), String>;
}
```

## 4. Public API Design

```rust
pub struct ResourceStore<T> {
    slots: Vec<Slot<T>>,
    free_list: Vec<u32>,
    keys: HashMap<String, ResourceId<T>>,
    max_entries: usize, // Strict capacity bound (prevents unbounded growth)
    subsystem: SubsystemId,
}

impl<T: Send + Sync + 'static> ResourceStore<T> {
    pub fn new(subsystem: SubsystemId, max_entries: usize) -> Self;
    pub fn register(
        &mut self,
        key: Option<String>,
        kind: &'static str,
        value: T,
        size_bytes: u64,
        tick: u64,
        memory: &MemoryBudgetManager,
    ) -> EngineResult<ResourceId<T>>;
    pub fn lookup_by_key(&self, key: &str) -> Option<ResourceId<T>>;
    pub fn get(&self, id: ResourceId<T>) -> Option<&T>;
    pub fn get_mut(&mut self, id: ResourceId<T>) -> Option<&mut T>;
    pub fn meta(&self, id: ResourceId<T>) -> Option<&ResourceMeta>;
    pub fn validate<V: ResourceValidator<T>>(
        &mut self,
        id: ResourceId<T>,
        validator: &V,
    ) -> EngineResult<()>;
    pub fn acquire(&mut self, id: ResourceId<T>, tick: u64) -> EngineResult<()>;
    pub fn release(&mut self, id: ResourceId<T>) -> EngineResult<u32>;
    pub fn remove(
        &mut self,
        id: ResourceId<T>,
        memory: &MemoryBudgetManager,
    ) -> EngineResult<T>; // Fails with ResourceInUse if ref_count > 0
    pub fn force_drain(&mut self, memory: &MemoryBudgetManager) -> usize; // Shutdown only
    pub fn stats(&self) -> ResourceStoreStats;
}
```

## 5. Ownership & Memory Budget Integration

1. `ResourceStore<T>` owns every `T` outright inside its slot table (no hidden `Rc` cycles or global registries).
2. `register()` checks capacity and duplicate logical `key` **before** reserving `size_bytes` from `MemoryBudgetManager`; if the budget hard cap rejects the reservation, `value` is dropped cleanly and `Err(EngineError::MemoryBudgetExceeded)` is returned with zero leaked entries.
3. `acquire()` only succeeds from `Validated` or `Active` (using checked `ref_count` arithmetic); `validate()` transitions to `ResourceState::Failed` on error.
4. `remove()` refuses to evict pinned resources (`ref_count > 0`), preventing use-after-remove logic bugs; on success, it removes any associated logical `key` from `self.keys` and returns `size_bytes` to `MemoryBudgetManager`.
5. `force_drain()` runs during deterministic engine shutdown, releasing all remaining reservations accurately.
6. Future Phase 3+ asset pipelines (textures, meshes, shaders, audio) simply instantiate typed `ResourceStore<TextureAsset>`, `ResourceStore<MeshAsset>`, etc., or coordinate them through a thin typed registry without rewriting handle safety or memory tracking.

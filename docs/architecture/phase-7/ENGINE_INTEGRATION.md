# HG Engine Integration

Sources:
- [`engines/hg-resource/src/integration.rs`](../../../engines/hg-resource/src/integration.rs)
- [`runtimes/hg-native-bin/src/main.rs`](../../../runtimes/hg-native-bin/src/main.rs)

## `ResourceEngineSubsystem` (`hg_core::Subsystem`)

- **Subsystem ID:** `RESOURCE_ENGINE_SUBSYSTEM_ID = SubsystemId::new("hg_resource_engine")`
- **Update Priority:** `5` (initializes ahead of Physics `10`, World `15`, Entity `20`, Graphics `30`)
- **Host wiring:** Mounted live inside `runtimes/hg-native-bin/src/main.rs` with a `16 MiB` soft / `32 MiB` hard `MemoryBudgetManager` entry.
- **`hg-performance` telemetry gauges** registered on `ctx.diagnostics.registry()`:
  - `hg.resource.total_resources`
  - `hg.resource.loaded_resources`
  - `hg.resource.pending_resources`
  - `hg.resource.cached_bytes` (unit: `bytes`)
  - `hg.resource.cache_hit_ratio`
  - `hg.resource.eviction_count`

## Cross-Engine Boundaries

- **HG Graphics:** `hg-resource` stores CPU payloads and metadata; GPU resource creation stays strictly inside `hg-graphics`.
- **HG World:** `WorldConfig`, `EnvironmentData`, `TerrainMetadata`, and `WorldGenConfig` load cleanly via `JsonImporter<T>`.
- **HG Physics:** Generic resource storage has zero dependency on physics internals.
- **HG Entity:** Entity components may store copyable `AssetHandle<T>` values; verified in `mounts_inside_hg_core_with_graphics_world_physics_and_entity` that destroying an entity never unloads or corrupts shared resources.

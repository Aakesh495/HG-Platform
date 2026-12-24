# HG Resource Engine — Architecture

`engines/hg-resource` (`LGPL-3.0-or-later`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`) is the centralized asset management crate for the HG Platform native runtime.

## Crate Dependencies (Strict DAG, Zero New External Crates)

```text
hg-performance (LGPL-3.0-or-later)
        ▲
hg-core (LGPL-3.0-or-later)     [reuses WorkerPool, MemoryBudgetManager, Subsystem]
        ▲
hg-resource (LGPL-3.0-or-later) [deps: hg-core, hg-performance, hex, serde, serde_json, sha2, thiserror]
        ▲
hg-native-bin (LGPL-3.0-or-later)
```

- Zero runtime dependencies on `hg-graphics`, `hg-world`, `hg-physics`, or `hg-entity` (verified together under `[dev-dependencies]` in `tests/resource_engine_tests.rs`).
- Zero dependencies from MIT-licensed launcher crates (`apps/hg-launcher`, `crates/*`, `runtimes/hg-native-client`).

## Module Map

| Module | Responsibility |
|---|---|
| `error.rs` | `ResourceResult<T>`, structured `ResourceError` |
| `identity.rs` | `AssetId`, `normalize_logical_path`, `ResourceKind`, `AssetHandle<T>`, `UntypedHandle`, `AssetLoadState` |
| `security.rs` | `ConfinedAssetRoot` (canonicalization, traversal/symlink rejection, `Read::take(limit+1)`) |
| `cache.rs` | `ResourceCachePolicy` (size-aware LRU + pin protection), `CacheStats` |
| `graph.rs` | `ResourceDependencyGraph` (forward/reverse maps, missing check, DFS cycle rollback, BFS reload order) |
| `pipeline.rs` | `ResourceImporter`, `DecodedPayload`, `ImportedMetadata`, `BinaryImporter`, `TextUtf8Importer`, `JsonImporter<T>`, SHA-256 hashing |
| `registry.rs` | `ResourceRegistry` (slot table, ref-count pinning, versioned reload swap, eviction, diagnostics) |
| `runtime.rs` | `AsyncResourceRuntime` (bounded dedup/cancel/priority wrapper over `hg_core::WorkerPool`) |
| `hot_reload.rs` | `HotReloadConfig`, `HotReloadWatcher` (disabled by default in release builds) |
| `diagnostics.rs` | `ResourceDiagnosticsSnapshot` |
| `integration.rs` | `ResourceEngineSubsystem` (`hg_core::Subsystem`, `update_priority: 5`) |

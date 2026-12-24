# Resource Memory Management

Sources:
- [`engines/hg-resource/src/cache.rs`](../../../engines/hg-resource/src/cache.rs)
- [`engines/hg-resource/src/integration.rs`](../../../engines/hg-resource/src/integration.rs)

## CPU Memory Accounting

- Tracks **CPU-side logical resource bytes** (`cpu_bytes` reported by importers) plus `pinned_bytes`, `budget_bytes`, and `eviction_count`.
- **GPU memory honesty:** Does **not** fabricate GPU VRAM figures when the active graphics backend (`HeadlessGraphicsBackend`) cannot measure VRAM.
- `ResourceEngineSubsystem` synchronizes `cache_stats().used_bytes` into `hg_core::MemoryBudgetManager` (only storing `reserved_bytes` when `try_reserve_raw` succeeds) and releases all reserved bytes on `shutdown()`.
- `AsyncResourceRuntime` bounds concurrent in-flight loads via `max_in_flight`, and `ConfinedAssetRoot` enforces per-file `max_file_bytes` before allocation.

# Resource Cache

Source: [`engines/hg-resource/src/cache.rs`](../../../engines/hg-resource/src/cache.rs)

## Eviction Policy: Size-Aware LRU with Active-Reference Protection

- Default budget: `DEFAULT_CACHE_BUDGET_BYTES = 128 MiB` (sized for 16 GB shared-memory APU systems).
- Tracks `used_bytes`, `pinned_bytes`, `budget_bytes`, `hits`, `misses`, and `evictions`.
- Uses a lazy FIFO queue `(AssetId, last_access_seq)` so lookup recency updates are `O(1)` amortized.
- Resources pinned via `ResourceRegistry::acquire(id)` (`ref_count > 0`) are **never** evicted and cannot be manually unloaded (`ResourceError::ResourcePinned`).

## Atomic Budget Enforcement

Before `ResourceRegistry::commit_decoded` mutates a slot:
1. `plan_evictions(needed_bytes, replacing)` calculates unpinned LRU victims needed to keep `projected <= budget_bytes`.
2. If even evicting every unpinned entry cannot satisfy `needed_bytes`, the planner restores popped entries and returns `Err(ResourceError::BudgetExceeded)` without harming existing live resources.
3. Victims are evicted (`AssetLoadState::Evicted`, metadata retained so they can be reloaded cleanly later) before inserting the new payload.

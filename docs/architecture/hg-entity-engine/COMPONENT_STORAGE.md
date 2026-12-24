# Component Storage

Source: [`engines/hg-entity/src/storage.rs`](../../../engines/hg-entity/src/storage.rs)

## Design

Each registered component type `T: Send + Sync + 'static` is stored inside its own `SparseSet<T>` column behind a `RwLock<Box<dyn AnyComponentStorage>>` in `EntityWorld`.

```text
sparse:         Vec<u32>   indexed by EntityId::index(); EMPTY_SLOT = u32::MAX
dense_entities: Vec<u32>   aligned 1:1 with dense_data
dense_data:     Vec<T>     contiguous component payload for cache-friendly scans
```

## Complexity & Guarantees

| Operation | Complexity | Allocation Behavior |
|---|---|---|
| `insert(entity_index, value)` | Amortized `O(1)` | Grows `sparse` to `idx + 1` if needed; pushes to dense vectors on new entry; replaces in place on existing entry |
| `remove(entity_index)` | `O(1)` | `swap_remove` on dense vectors; patches moved entity's `sparse` slot |
| `get(entity_index)` / `get_mut` | `O(1)` | Zero allocation; bounds-checked |
| `contains(entity_index)` | `O(1)` | Zero allocation |
| `iter()` / `iter_mut()` | `O(len)` | Linear scan of contiguous `dense_data` |
| `shrink_to_fit()` | `O(sparse_tail + len)` | Trims trailing `EMPTY_SLOT` entries from `sparse`, then shrinks all three vectors |

## Safety & Cleanup

- Zero `unsafe` code (`#![forbid(unsafe_code)]`). All indexing is bounds-checked.
- `AnyComponentStorage::remove_by_index(u32)` allows `EntityWorld` to clean up every component belonging to a destroyed entity without knowing concrete `T`.
- `EntityWorld::close()` clears every component column and the allocator, then rejects subsequent mutations with `EntityError::WorldClosed`.
- `estimated_bytes()` computes `sparse.capacity() * 4 + dense_entities.capacity() * 4 + dense_data.capacity() * size_of::<T>()`.

## Known Limitations

- If a single entity has a very large `index` relative to `dense_data.len()`, `sparse` grows linearly up to `max_index + 1` (`4 bytes` per slot index). For worlds with high spawn/destroy churn, FIFO slot reuse bounds the high-water mark, and `shrink_to_fit()` reclaims trailing empty slots.
- Components must implement `Send + Sync + 'static` so `EntityWorld` can satisfy `hg_core::Subsystem: Send + 'static` and support safe `RwLock` access.

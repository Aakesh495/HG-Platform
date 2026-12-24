# Entity Identity and Lifecycle

Source: [`engines/hg-entity/src/entity.rs`](../../../engines/hg-entity/src/entity.rs)

## Identifiers

### `EntityWorldId`
- Wraps a `u64` identifying an entity world instance.
- `EntityWorldId::next()` allocates a process-unique monotonic identifier; `EntityWorldId::from_raw(u64)` supports deterministic tests.
- Every handle carries its owning `EntityWorldId`, so cross-world handles are rejected with `EntityError::WorldMismatch`.

### `EntityId`
- Compact copyable handle containing:
  - `world_id: EntityWorldId` (`u64`)
  - `index: u32` (slot index within the world)
  - `generation: NonZeroU32` (non-zero generation distinguishing reused slots)
- `packed_local_key()` produces `(generation << 32) | index` for compact intra-world maps.
- Stale handles (wrong generation, destroyed, or retired slot) return `EntityError::StaleEntity`.

## Lifecycle States

```text
create() ──► Created ──► activate() ──► Active
   │                        │             │
   └── spawn_active() ───────────────────►│
                            │             │
                            ▼             ▼
                     mark_pending_destroy()
                            │
                            ▼
                      PendingDestroy
                            │
                            ▼
                 flush_pending_destroys() / destroy()
                            │
            ┌───────────────┴───────────────┐
            │ gen < u32::MAX                │ gen == u32::MAX
            ▼                               ▼
    Recycled (gen + 1,               Destroyed (retired = true,
     queued in FIFO free_list)        never reused / never wraps)
```

| State | Meaning | Included in Queries? |
|---|---|---|
| `Created` | Slot allocated, awaiting activation | No |
| `Active` | Live entity participating in systems and queries | Yes |
| `PendingDestroy` | Marked for end-of-tick deferred removal | No |
| `Destroyed` | Permanently destroyed and retired (`u32::MAX` generation) | No |
| `Recycled` | Destroyed with incremented generation, waiting in FIFO `free_list` | No |

## Slot Allocation & Reuse

- `EntityAllocator::new(world_id, max_entities)` rejects `max_entities == 0` or `> u32::MAX`.
- Default hard cap: `DEFAULT_MAX_ENTITIES = 1_048_576`.
- `create()` pops from the front of the FIFO `free_list` when non-empty (incrementing `recycled_total`), or appends a new slot starting at `NonZeroU32::MIN`.
- `destroy()` checks world ownership, slot bounds, `retired == false`, and exact `generation` match before mutating counters.
- When `slot.generation.checked_add(1)` returns `None` (`u32::MAX`), the slot is marked `retired = true`, state becomes `Destroyed`, `retired_count` increments, and the slot is **never** added back to `free_list`. This eliminates generation wrap-around aliasing.
- `EntityWorld::flush_pending_destroys()` removes all components for queued handles and calls `destroy()` on each handle after system execution completes.

## Memory Estimation

`EntityAllocator::estimated_bytes()` sums capacities of `slots`, `free_list`, and `pending_destroy` backing vectors for reporting into `EntityDiagnosticsSnapshot` and `hg_core::MemoryBudgetManager`.

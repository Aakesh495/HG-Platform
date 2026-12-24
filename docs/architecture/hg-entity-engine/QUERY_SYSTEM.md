# Query System

Source: [`engines/hg-entity/src/world.rs`](../../../engines/hg-entity/src/world.rs)

## Supported Query Methods

All query methods require the world to be open (`ensure_open()`), return `EntityResult<usize>` (count of visited active entities), update `query_count` and `last_query_us`, and skip entities in `Created` or `PendingDestroy` states.

| Method | Access Pattern | Unregistered Component | Aliasing / Borrow Check |
|---|---|---|---|
| `for_each_one::<A>(f)` | `(EntityId, &A)` | `Err(UnregisteredComponent)` | `RwLock::try_read` |
| `for_each_one_mut::<A>(f)` | `(EntityId, &mut A)` | `Err(UnregisteredComponent)` | `RwLock::try_write` |
| `for_each_two::<A, B>(f)` | `(EntityId, &A, &B)` | `Err(UnregisteredComponent)` | Separate `try_read` guards; iterates smaller dense set |
| `for_each_two_mut::<A, B>(f)` | `(EntityId, &mut A, &mut B)` | `Err(UnregisteredComponent)` | Rejects `TypeId::of::<A>() == TypeId::of::<B>()` with `ComponentBorrowConflict`; separate `try_write` guards; iterates smaller dense set |
| `for_each_two_without::<A, B, C>(f)` | `(EntityId, &A, &B)` excluding `C` | `A`/`B` required; unregistered `C` treated as empty exclusion set | `try_read` on `A`, `B`, and `C` (when registered) |
| `collect_entities_with::<A>()` | `Vec<EntityId>` | `Err(UnregisteredComponent)` | Delegates to `for_each_one::<A>` |

## Zero-Allocation Iteration & Aliasing Safety

- Closure-based iteration holds column `RwLock` guards across the loop with zero heap allocation per query (except `collect_entities_with`, which explicitly collects handles for safe structural mutation afterward).
- Because `for_each_two_mut::<A, B>` checks `TypeId::of::<A>() == TypeId::of::<B>()` before acquiring guards, mutable self-aliasing is impossible and returns `EntityError::ComponentBorrowConflict`.
- If caller code attempts a nested conflicting access to the same column inside a query closure, `try_read`/`try_write` returns `EntityError::ComponentBorrowConflict` instead of deadlocking or panicking.

## Structural Mutation During Queries

- Queries take `&self`, preventing direct `destroy_entity` or `insert`/`remove` during iteration.
- Callers can safely defer deletions via `collect_entities_with`, `mark_pending_destroy`, and `flush_pending_destroys` (which `EntityScheduler::run_tick` executes automatically after all enabled systems finish).

## Current Limitations

- Arity is currently 1- and 2-component queries plus 2-with-1-exclusion (`for_each_two_without`). Higher-arity queries (3+ components) can be composed via `with_component` lookups inside the closure or added later if benchmarks show need.
- `for_each_two_without::<A, B, C>` currently iterates `set_a.iter()` directly (rather than picking `min(set_a.len(), set_b.len())`). For asymmetric component counts, pass the rarer component as `A`.
- No parallel query execution is enabled yet; queries are deterministic and sequential.

# Resource Dependency Graph

Source: [`engines/hg-resource/src/graph.rs`](../../../engines/hg-resource/src/graph.rs)

## Structure

`ResourceDependencyGraph` maintains synchronized forward (`deps: HashMap<AssetId, HashSet<AssetId>>`) and reverse (`rev_deps: HashMap<AssetId, HashSet<AssetId>>`) adjacency maps with a configurable recursion bound (`DEFAULT_MAX_DEPENDENCY_DEPTH = 32`).

## Safety & Invariants

- **Self-cycle rejection:** Immediate `Err(ResourceError::CircularDependency)` before modifying maps.
- **Transactional cycle rollback:** `set_dependencies(asset, targets)` runs DFS cycle detection from `asset`; if a cycle or depth overflow is found, previous edges are restored atomically and `failure_count` increments.
- **Missing dependency check:** `validate_exists(asset, exists_fn)` returns `Err(ResourceError::MissingDependency)` when any referenced asset is absent.
- **Node cleanup:** `ResourceRegistry::remove(id)` removes both forward and reverse edges cleanly.
- **Reload propagation:** `reload_propagation_order(changed)` computes a deterministic sorted breadth-first list of transitive dependents, rejecting graphs exceeding `max_depth` with `ResourceError::DependencyDepthExceeded`.

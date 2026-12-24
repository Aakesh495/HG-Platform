# Testing and Validation

## `hg-resource` Automated Test Suite

File: [`engines/hg-resource/tests/resource_engine_tests.rs`](../../../engines/hg-resource/tests/resource_engine_tests.rs) (6 integration tests, 0 failed, 0 ignored):

1. `identity_handles_path_confinement_size_limit_and_type_validation` — traversal/drive rejection, `FileTooLarge`, normalized slash identity, UTF-8 decode failure, type mismatch, generation-bumped stale handle rejection.
2. `cache_lru_eviction_pin_protection_and_budget_enforcement` — pin blocks manual unload & eviction, unpinned LRU victim evicted, over-budget insert fails cleanly preserving live assets.
3. `dependency_graph_validation_cycle_detection_and_reload_propagation` — missing dep error, atomic DFS cycle rollback, transitive BFS reload order.
4. `async_loading_deduplicates_cancels_and_commits_via_hg_core_worker_pool` — dedup returns `Ok(false)`, runs on `hg_core::WorkerPool`, drains & commits cleanly.
5. `hot_reload_updates_valid_json_and_preserves_live_asset_on_corrupt_reload` — mtime+SHA-256 change detection, version increment `1 → 2`, corrupt JSON reload leaves live valid payload intact.
6. `mounts_inside_hg_core_with_graphics_world_physics_and_entity` — entity destruction does not harm shared resource, all 5 engines mount inside `hg_core::Engine`, budget reservation, JSON diagnostics round-trip, `hg.resource.*` gauges.

## Full Workspace Validation (Single Run)

| Check | Command | Result |
|---|---|---|
| Formatting | `cargo fmt --all -- --check` | PASS |
| Workspace check | `cargo check --workspace --all-targets` | PASS (pre-existing local GNU `winres` warning only) |
| Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | PASS (zero warnings in `hg-resource`) |
| Workspace tests | `cargo test --workspace --no-fail-fast` | PASS — **221 passed; 0 failed; 10 ignored** across 52 suites |
| Documentation | `cargo doc -p hg-core -p hg-entity -p hg-physics -p hg-graphics -p hg-world -p hg-resource --no-deps` | PASS (0 warnings) |
| Release build | `cargo build --workspace --release` | PASS |

## Security, Licensing & Boundary Verification

- **`unsafe` audit (`engines/hg-resource/src/*.rs`):** `#![forbid(unsafe_code)]` enforced; only 1 keyword match (the `#![forbid(unsafe_code)]` attribute itself).
- **License:** `LGPL-3.0-or-later`.
- **MIT/LGPL boundary:** `0` LGPL matches in `hg-launcher` and `hg-native-client` (`cargo tree -e normal`).
- **Dependencies:** `0` external crates added or upgraded (only existing workspace crates `hex`, `serde`, `serde_json`, `sha2`, `thiserror`, dev-dep `tempfile`).

# Testing and Validation (`hg-mod-engine`)

## Test Suite (`engines/hg-mod-engine/tests/mod_engine_tests.rs`)

All tests run offline using isolated `tempfile` directories and a pure-Rust minimal WebAssembly binary builder (zero external test dependencies).

| Test Function | Covers |
|---|---|
| `manifest_strict_schema_ids_versions_and_compatibility` | Strict `deny_unknown_fields`, unsupported format version, invalid/reserved `ModId`s, SemVer & range validation, HG Engine/API compatibility |
| `archive_security_rejects_traversal_reserved_collisions_bombs_and_bad_hash` | Path traversal, zip-slip, Windows reserved names (`CON`/`NUL`/`COM1`/`LPT9`), ADS `:`, trailing dots/spaces, case-insensitive collisions, entry count limit, per-entry size limit, zip-bomb compression ratio (`> 100:1`), SHA-256 mismatch, atomic install/discover/uninstall |
| `dependency_resolver_handles_graphs_optionals_cycles_conflicts_and_versions` | Diamond graph determinism (order-independent), skipped optional deps, missing dep, version mismatch, explicit conflict, DFS cycle path reporting |
| `wasm_sandbox_enforces_fuel_memory_table_capabilities_and_isolation` | Valid `hg_mod_v1` call, `OutOfFuel` infinite-loop termination, `memory.grow` cap (`-1`), `table.grow` cap (`-1`), WASI FS/net/env import rejection, denied capability trap isolation, invalid WASM module rejection, sibling isolation |
| `lifecycle_events_config_resources_networking_and_hot_reload_work_end_to_end` | Lifecycle transitions, priority/error-isolated events, recursion guard, bounded queue, unsubscribe cleanup, config v1→v2 migration, corrupt-config `.corrupt` backup recovery, cross-mod write denial, secret-key ban, resource namespace isolation & protected core blocking, owner cleanup, hot reload & non-hot-reloadable rollback, `HGMN` networking compatibility handshake |
| `mod_engine_subsystem_mounts_cleanly_in_hg_core` | `ModEngineSubsystem` lifecycle, `MemoryBudgetManager` registration, `hg.mod.active_mods` gauge |

## Companion Engine Test Added

- `engines/hg-resource/tests/resource_engine_tests.rs::ownership_protection_access_check_and_owner_cleanup` — verifies protected core asset protection, ownership isolation, host access (`None`), pin-blocked atomic `remove_by_owner`, and clean removal.

## Regression Results (Local, Windows 11 GNU)

- `cargo test --workspace --locked --no-fail-fast`: **61 suites, 242 passed, 0 failed, 10 ignored** (all existing HG Launcher and Phase 1–9 engine tests intact).
- `cargo test -p hg-mod-engine --release --locked`: **PASS**.
- MIT/LGPL boundary (`cargo tree -e normal`): `LAUNCHER_LGPL_MATCHES=0`, `CLIENT_LGPL_MATCHES=0`.

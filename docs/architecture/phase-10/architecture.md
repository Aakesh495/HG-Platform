# HG Mod Engine — Architecture

## Crate & Licensing Boundary

- **Crate:** `engines/hg-mod-engine` (`LGPL-3.0-or-later`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`)
- **MIT separation:** `apps/hg-launcher` (including the existing Minecraft Java `mod_manager/`) and `runtimes/hg-native-client` remain strictly `MIT` with zero dependency on `engines/hg-mod-engine`.
- **Layering:** Zero `engines/*` crates depend on `crates/*`. Host wiring occurs exclusively in `runtimes/hg-native-bin/src/main.rs` via `ModEngineSubsystem`.

## Module Layout

| Module | Responsibility | Status |
|---|---|---|
| `config.rs` | Validated `ModEngineConfig` and hard resource bounds | Implemented & Tested |
| `error.rs` | Structured `ModError` / `ModResult` | Implemented & Tested |
| `identity/` | `ModId`, `ModVersion`, `ModVersionReq`, `ModIdentity` | Implemented & Tested |
| `lifecycle/` | `ModState` state machine & `ModLifecycleEvent` | Implemented & Tested |
| `permissions/` | Deny-by-default `ModCapability` & immutable `ModPermissions` | Implemented & Tested |
| `manifest/` | Strict `.hgmod` v1 `ModManifest` (`deny_unknown_fields`) | Implemented & Tested |
| `archive/` | Path confinement, Windows checks, zip-bomb/SHA-256 guards, atomic writes | Implemented & Tested |
| `package/` | `ModPackage`, discovery, atomic install/uninstall | Implemented & Tested |
| `dependency/` | Deterministic SemVer Kahn resolver & DFS cycle path diagnostics | Implemented & Tested |
| `storage/` | Per-mod isolated storage, versioned config, migration, corruption recovery | Implemented & Tested |
| `events/` | Bounded typed `ModEventDispatcher` with priority, recursion & error isolation | Implemented & Tested |
| `resources/` | Namespaced `hg-resource` adapter (`mods/<mod_id>/<path>`) | Implemented & Tested |
| `networking/` | `HGMN` compatibility handshake over `hg_networking::MessageType::Payload` | Implemented & Tested |
| `hot_reload/` | Scoped eligibility validation & `HotReloadReport` | Implemented & Tested |
| `runtime/declarative.rs` | Data-driven zero-code `DeclarativeRuntime` | Implemented & Tested |
| `runtime/wasm.rs` | Pure-Rust `wasmi` `2.0.6` sandbox (`--features wasm-runtime`) | Implemented & Tested |
| `diagnostics/` | Redacted `ModEngineDiagnosticsSnapshot` & `sanitize_mod_log` | Implemented & Tested |
| `engine.rs` | `ModEngine` orchestrator & `ModEngineSubsystem` (`hg-core`, `hg.mod.*` gauges) | Implemented & Tested |

## Platform Integration

- **`hg-core`:** Single `ModEngineSubsystem` mounted in `runtimes/hg-native-bin/src/main.rs` (since `SubsystemRegistry` locks after init). Reserves logical budget via `MemoryBudgetManager`.
- **`hg-performance`:** Exports `hg.mod.installed_mods`, `discovered_mods`, `active_mods`, `failed_mods`, `last_load_duration_us`, `total_fuel_consumed`, `total_memory_bytes`, `event_queue_depth`, `total_resource_registrations`, `dependency_resolution_us`.
- **`hg-resource`:** Additive optional ownership/protection fields and `remove_by_owner`.
- **`hg-networking`:** Unchanged wire protocol; mod compatibility exchanged inside `MessageType::Payload`.

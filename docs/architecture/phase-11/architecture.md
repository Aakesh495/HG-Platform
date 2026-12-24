# HG Scripting Engine Architecture

## Crate Layout (`engines/hg-scripting-engine`)

| Module | Responsibility |
| --- | --- |
| `api` | `hg_script_v1` constants, status codes, SemVer compatibility check, `compute_script_set_digest` |
| `config` | Validated `ScriptingEngineConfig` with conservative bounds for Ryzen 7 5825U / 16 GB RAM |
| `diagnostics` | Redacted `hg.script.*` snapshot structs (`ScriptDiagnosticsSnapshot`, `ScriptStatusSnapshot`) |
| `engine` | `ScriptingEngine` orchestrator and `ScriptingEngineSubsystem` (`hg-core::Subsystem`) |
| `error` | Typed `ScriptError` and `ScriptResult<T>` |
| `events` | `ScriptEventBridge` reusing `hg_mod_engine::ModEventDispatcher` |
| `manifest` | Strict `#[serde(deny_unknown_fields)]` `ScriptManifest` v1 |
| `permissions` | Deny-by-default `ScriptCapability` and `ScriptPermissions::from_parent_mod` |
| `reload` | `validate_script_reload` and `ScriptReloadReport` |
| `runtime` | `ScriptRuntime` trait and `WasmScriptRuntime` (`wasmi 2.0.6`, zero WASI) |
| `scheduler` | Bounded `ScriptScheduler` with weighted priority fairness and `FailurePolicy` |
| `script` | `ScriptId`, `ScriptVersion`, `ScriptOwner`, `ScriptPriority`, `ScriptLifecycleState` |
| `storage` | Isolated `ScriptStorage` reusing `hg-mod-engine` path confinement and symlink checks |

## Integration Boundaries

- **HG Core (`hg-core`):** `ScriptingEngineSubsystem` registers with `id = "hg_scripting_engine"`,
  `dependencies = &["hg_mod_engine"]`, `update_priority = 29`.
- **HG Mod Engine (`hg-mod-engine`):** Shares `Arc<wasmi::Engine>`, enforces parent-mod capability
  bounds via `ModEngine::permissions_of`, and reuses `ModEventDispatcher`, `sanitize_mod_log`,
  `sha256_hex`, and path confinement helpers.
- **HG Resource (`hg-resource`):** Scripts can only query existence of pre-approved logical keys
  via `hg_script_resource_exists` (read-only); no raw filesystem or arbitrary registry mutation.
- **HG Networking (`hg-networking`):** `ScriptCompatibilityEntry` + `compute_script_set_digest`
  provide deterministic SHA-256 session compatibility digests without bypassing transport security.
- **HG Performance (`hg-performance`):** Exposes redacted `hg.script.*` gauges synchronized on
  `init`, `start`, `fixed_update`, and `shutdown`.
- **HG Native Runtime (`runtimes/hg-native-bin`):** Mounts `ScriptingEngineSubsystem` sharing
  `ModEngineSubsystem`'s `wasmi::Engine` with fail-closed defaults.

## MIT / LGPL Boundary

`hg-scripting-engine` is licensed under `LGPL-3.0-or-later` and uses `#![forbid(unsafe_code)]`.
MIT-licensed launcher crates (`apps/hg-launcher`, `crates/*`, `runtimes/hg-native-client`) must
never depend on `hg-scripting-engine`.

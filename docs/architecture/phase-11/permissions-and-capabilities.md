# Permissions and Capabilities

All scripting capabilities are **deny-by-default** and enforced at both registration time and
inside every `hg_script_v1` host function boundary.

| ScriptCapability | ABI ID | Required Parent `ModCapability` |
| --- | --- | --- |
| `ReadTick` | `1` | `HostQuery` |
| `ReadIdentity` | `2` | `HostQuery` |
| `Log` | `3` | `Log` |
| `ReadConfig` | `4` | `ReadOwnData` |
| `ReadStorage` | `5` | `ReadOwnData` |
| `WriteStorage` | `6` | `WriteOwnData` |
| `SubscribeEvents` | `7` | `SubscribeEvents` |
| `LookupResource` | `8` | `ReadDeclaredAssets` |
| `ScheduleDeferredTask` | `9` | `HostQuery` |
| `SendScriptNetwork` | `10` | `SendModNetwork` |

When registered via `ScriptingEngine::register_mod_script`, `ScriptPermissions::from_parent_mod`
ensures a script can **never** receive a capability unless both the host allowlist and the parent
mod's granted permissions authorize it. Denials are counted in `hg.script.capability_denial_count`.

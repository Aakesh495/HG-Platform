# Mod Engine Integration

Phase 11 builds directly on Phase 10 / 10.1 (`hg-mod-engine`) with minimal additive read-only
getters (`shared_wasm_engine`, `permissions_of`, `manifest_of`):

- **Single WASM Engine:** `ScriptingEngine::with_shared_mod_wasm_engine` clones the
  `Arc<wasmi::Engine>` owned by `ModEngine`. Both subsystems share the same VM inside
  `hg-native-bin`.
- **Ownership & Privilege Bounding:** `ScriptingEngine::register_mod_script` verifies the parent
  mod is registered and in a loadable state (`Resolved`/`Prepared`/`Loaded`/`Active`), then
  evaluates `ScriptPermissions::from_parent_mod`. Scripts can never exceed their parent mod's
  granted capabilities.
- **Lifecycle Cleanup:** `unload_mod_scripts` unloads all scripts owned by a mod when the mod
  unloads; `remove_mod_scripts_and_storage` deregisters them and deletes isolated script storage.
- **Unsigned Package Policy Preserved:** Phase 10.1's fail-closed `allow_unsigned_local = false`
  default is untouched and regression-tested.
- **Subsystem Ordering:** `ScriptingEngineSubsystem` declares `dependencies = &[MOD_ENGINE_SUBSYSTEM_ID]`
  and `update_priority = 29` (after `hg_mod_engine` at `28`).

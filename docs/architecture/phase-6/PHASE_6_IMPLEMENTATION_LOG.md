# HG Platform — Phase 6 Implementation Log

Base commit: `36ebf96` (Phase 5 CI 4/4 green). All Phase 6 changes remain **unstaged** for review. Zero new dependencies were added (`Cargo.toml` and `Cargo.lock` unchanged).

## Changes Implemented

1. **Background Operation Guards & Stale-State Cleanup (`apps/hg-launcher/src/app/state.rs`, `application.rs`)**
   - Added `modpack_busy: bool`, `world_op_busy: bool`, `AppEvent::ModpackOpDone { message, is_error, refresh }`, and `AppEvent::WorldOpDone { message, is_error, refresh }`.
   - Cleared `pending_mod_profile_switch` and `renaming_mod_profile` whenever `selected_inst_id` changes so stale confirmation banners or rename drafts from a previous installation cannot leak into the newly selected one.

2. **Modpack & Backup Studio Reliability (`apps/hg-launcher/src/ui/modpacks.rs`)**
   - Added `loading_state_card` while `state.modpack_busy` is true.
   - Wrapped `Import .mrpack...`, `Export .mrpack...`, `Create Backup Snapshot`, `Restore Backup File...`, `Restore`, and `Delete` with `ui.add_enabled_ui(!state.modpack_busy, ...)` to prevent duplicate concurrent mutations on the same instance.
   - Routed all background completions through `AppEvent::ModpackOpDone` so `modpack_busy` clears cleanly on success, error, or task panic.

3. **World Backup / Restore / Recovery Responsiveness (`apps/hg-launcher/src/ui/worlds.rs`)**
   - Moved `backup_world_zip` off the UI thread onto `tokio::task::spawn_blocking` (previously ran synchronously on the UI thread).
   - Added `loading_state_card` while `state.world_op_busy` is true.
   - Guarded `Recover All World Staging`, per-world `Recover Staging`, `Backup ZIP`, and `Restore ZIP...` with `ui.add_enabled_ui(!state.world_op_busy, ...)`.
   - Routed all completions through `AppEvent::WorldOpDone`.

4. **Automated Disposable End-to-End Workflow Suite (`apps/hg-launcher/tests/phase6_e2e_workflows.rs`)**
   - Exercises Steam VDF/ACF discovery → duplicate avoidance → relink conflict error → game profile CRUD → corrupt JAR rejection → local JAR import → non-mutating pre-switch dependency preview → fail-safe backup + switch → `.mrpack` export/import → backup restore → canonical `..` traversal delete rejection → world backup/restore → interrupted staging recovery → instance integrity check → `TelemetryHistory::push_at` real window timestamps → mocked Modrinth SHA-1 update check (confirming installed JAR bytes untouched) → full simulated launcher restart (`drop(db)` + reopen).
   - **Real bug caught & fixed during E2E execution:** Valve's ACF/VDF files are line-based; single-line fixture strings in both `phase6_e2e_workflows.rs` and the disposable `hg-walkthrough` kit were updated to Valve's standard multi-line format.
   - **Real test assertion caught & fixed:** Backup traversal escape fixture needed two `..` segments from `data-dir/backups` to target `tmp/do-not-delete.zip` and verify canonical rejection.

## Verification of Existing Non-Regression Properties
- `git grep "diagnostics_snapshot|list_perf_sessions|list_mod_profiles|list_all_game_profiles" apps/hg-launcher/src/`: **0** per-frame UI-thread calls (`AppState` caches only).
- `git diff -- Cargo.toml Cargo.lock`: empty (**0** dependency changes).
- `git diff | Select-String "^\+.*unsafe "`: **0** matches.
- `cargo tree -p hg-launcher -e normal` / `hg-native-client`: **0** LGPL matches.

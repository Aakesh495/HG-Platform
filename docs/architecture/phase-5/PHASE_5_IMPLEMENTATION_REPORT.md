# HG Platform — Phase 5 Implementation Report

## Verdict: **COMPLETE WITH LIMITATIONS**

All nine audited Phase 5 remaining work items are implemented, wired into the UI, formatted, Clippy-clean, doc-built, tested in a single full workspace run, and release-built on Windows. Changes are left **unstaged** in the working tree on branch `phase-2/hg-core-engine` (base HEAD `8d77b41`). Zero commits or pushes were made, no Phase 6 work was started, and all pre-existing unrelated untracked files were preserved intact.

---

## 1. Gap-to-Code Traceability (UI Entry Point → Backend → Tests)

| Gap Area | UI Entry Point | Backend Function(s) | Test(s) |
|---|---|---|---|
| **Steam Discovery** | `ui/library.rs`: **Scan Steam**, **Scan Steam Folder...**, **Discovered Steam Games** panel (`REGISTERED` / `NEW` badges, **Register**, **Register All New**) | `services/game_library.rs`: `discover_steam_games`, `find_steam_root`, `find_primary_game_exe`, `parse_steam_library_paths`, `parse_steam_appmanifest`, `scan_steamapps_manifests` | `services::game_library::tests::discovers_steam_games_deduplicates_and_rejects_missing_root`, `parses_steam_vdf_and_acf_and_rejects_oversized` |
| **Game & Mod Profiles (CRUD, No `.take(6)` Cap)** | `ui/library.rs`: **New Profile**, inline editor (`name`, `launch_args`, `working_dir`, `notes`), **Apply**, **Edit**, **Clone**, **Delete (`×`)** in collapsible list (`game_profiles_cache`). `ui/mods.rs`: name input, **Backup before switch** checkbox, **Save Mod Profile**, **Apply**, **Rename**, **Clone**, **Delete (`×`)** in collapsible list (`mod_profiles_cache`). | `database/connection.rs`: `list_all_game_profiles`, `upsert_game_profile`, `apply_game_profile`, `delete_game_profile`, `rename_mod_profile`, `save_mod_profile_with_entries`, `delete_mod_profile`. `services/game_library.rs`: `validate_launch_args`. | `services::game_library::tests::launch_arg_validation_and_v6_profiles_and_perf_sessions`, `mod_manager::profiles::tests::sqlite_v5_mod_profiles_and_backup_index_roundtrip`, `captures_and_switches_mod_profiles_safely` |
| **Mod Dependency Validation** | `ui/mods.rs`: **Validate Deps** button + results card (duplicate IDs, missing deps, incompatible versions, cycles, unsupported JARs) + automatic post-switch dependency warning on profile apply | `mod_manager/dependencies.rs`: `scan_local_mod_dependencies` (`fabric.mod.json`, `quilt.mod.json`, `META-INF/neoforge.mods.toml`, `META-INF/mods.toml`), `validate_local_dependency_graph` (duplicate-ID overwrite bug fixed) | `mod_manager::dependencies::tests::validates_clean_graph_and_detects_missing_and_incompatible_deps`, `detects_duplicate_mod_ids_and_cycles`, `scans_fabric_neoforge_and_flags_unsupported_jars` |
| **Modpack Export & Backup Index** | `ui/mods.rs`: Compatibility Manager subtab `3` (`Modpacks & Backups`) → `ui/modpacks.rs::render_modpacks` (**Import .mrpack...**, **Export .mrpack...**, **Create Backup Snapshot**, **Restore Backup File...**, **Backup Index** with **Restore** & **Delete** via `ConfirmAction::DeleteBackup` modal) | `mod_manager/installer.rs`: `import_mrpack`, `export_mrpack`, `create_backup_snapshot`. `mod_manager/profiles.rs`: `restore_backup_archive`. `database/connection.rs`: `insert_backup_entry`, `list_backup_entries_for_target`, `delete_backup_entry`. | `mod_manager::installer::tests::mrpack_export_and_import_roundtrip_preserves_overrides`, `backup_snapshot_is_atomic_and_prunes_only_old_hg_backups`, `mod_manager::profiles::tests::restore_backup_archive_swaps_valid_and_rejects_traversal` |
| **Modrinth Hash-Based Mod Updates** | `ui/mods.rs`: **Check Updates** button + panel showing available updates, up-to-date count, unmatched files, API errors, and HTTPS **Open Download** button (never silently replaces installed JARs) | `mod_manager/modrinth.rs`: `check_mod_updates_by_hashes`, `check_mod_updates_with_base` (SHA-1 batch query against Modrinth v2 `POST /version_files/update`) | `mod_manager::modrinth::tests::modrinth_hash_update_checker_detects_update_up_to_date_and_http_error` |
| **In-App Update Checks** | `ui/settings.rs` (`General` & `About`): **Manifest URL (HTTPS)** input, **Check for Updates** button, formatted `last_update_check_at`, status pills (`UP TO DATE`, `UPDATE AVAILABLE`, `FAIL-CLOSED`), HTTPS **Release Notes** link | `crates/hg-network/src/lib.rs`: `fetch_and_verify_release_manifest`. `crates/hg-security/src/manifest.rs`: `TrustedKeyRing::new()`, `VerificationPolicy::at()`, `verify_signed_manifest`. `app/state.rs`: `AppEvent::UpdateCheckFinished` persisting `last_update_check_at`. | `hg_network::tests::manifest_fetch_rejects_non_https_and_userinfo_urls`, `hg_security::manifest::tests::*` (10 tests), `database::migrations::tests::settings_last_update_check_at_persists_across_migration` |
| **World Staging Recovery** | `ui/worlds.rs`: orphaned `.hg-prev`/`.hg-stage` banner (**Recover All World Staging**) + per-world **Recover Staging** button (off-thread `spawn_blocking`) | `crates/hg-security/src/lib.rs`: `has_interrupted_staging`, `recover_interrupted_staging` (never overwrites an existing world folder) | `hg_security::tests::verify_zip_integrity_and_recover_interrupted_staging` (covers both missing-world restore and existing-world preservation) |
| **Perf Sessions & CPU Frequency** | `ui/performance.rs`: **Measure CPU Freq** on-demand button (`MEASURED`/`UNSUPPORTED` badge), session note input, **Save Session**, **Export JSON...**, scrollable collapsible list of all saved sessions with **Edit Note** & **Delete (`×`)** | `crates/hg-hardware/src/lib.rs`: `TelemetryHistory::summarize()`, `detect_cpu_frequency_mhz()`. `database/connection.rs`: `insert_perf_session`, `list_perf_sessions` (limit cap 500), `update_perf_session_notes`, `delete_perf_session`. | `hg_hardware::tests::telemetry_history_enforces_capacity_and_clamps_percentages`, `services::game_library::tests::launch_arg_validation_and_v6_profiles_and_perf_sessions` |
| **Doctor Deduplication & Cached DB Queries** | `ui/mods.rs` subtab `1` calls `ui/doctor.rs::render_doctor` (duplicate `render_game_doctor_section` removed). All profile/backup/session lists read from `AppState` caches — zero per-frame SQLite `list_*` calls in `ui/`. | `app/state.rs`: `game_profiles_cache`, `mod_profiles_cache`, `backup_entries_cache`, `perf_sessions_cache`, plus `refresh_game_profiles`, `refresh_mod_profiles`, `refresh_backup_entries`, `refresh_perf_sessions`. | Verified via `git grep "\.db\.list_" apps/hg-launcher/src/ui/` (click handlers only) and full workspace tests |

---

## 2. Local Verification Results (Final Unstaged Working Tree)

| Check | Command | Result |
|---|---|---|
| Formatting | `cargo fmt --all -- --check` | **PASS** |
| Lint | `cargo clippy --workspace --all-targets -- -D warnings` | **PASS** |
| Core Engine Docs | `cargo doc -p hg-core --no-deps` | **PASS** |
| Full Workspace Tests (single run) | `cargo test --workspace --no-fail-fast` | **PASS — 38 suites, 194 passed, 0 failed, 10 ignored** |
| Release Build | `cargo build --workspace --release` | **PASS (6m 04s)** |
| MIT/LGPL Boundary | `cargo tree -p hg-launcher -e normal` & `hg-native-client` | **PASS (0 LGPL matches)** |
| Dependencies | `git diff -- Cargo.toml Cargo.lock` | **PASS (empty — 0 new deps)** |
| `unsafe` Audit | `git diff \| Select-String "^\+.*unsafe "` | **PASS (0 added `unsafe` lines; `#![forbid(unsafe_code)]` preserved in `hg-core`)** |

> **Local Windows GNU build note:** Passing `CC_x86_64_pc_windows_gnu` and `AR_x86_64_pc_windows_gnu` pointing to `D:\Aakesh\Tools\w64devkit\bin\{gcc,ar}.exe` without adding `w64devkit\bin` to `PATH` lets `cc-rs` build `ring`/`libsqlite3-sys` while `rustc` uses its bundled `self-contained/libgcc_eh.a`. The pre-existing `winres compile failed: program not found` warning occurs locally on GNU only (CI MSVC builds cleanly).

---

## 3. GitHub Actions CI Status (Separate from Local Results)
- **Has CI run on these Phase 5 changes? NO.**
- Latest run (`gh run list --limit 3`): `50820771556` — `docs(architecture): complete Phase 4 final audit` (`8d77b41`, `push`, `2026-12-21T14:20:06Z`, `success`).
- Remote `Windows`, `MSRV (Rust 1.89.0)`, `cargo-audit`, and `cargo-deny` jobs will run only after the user approves committing and pushing.

---

## 4. Limitations & Justified Deferrals
1. **CI pending:** Uncommitted local changes have not yet run on GitHub Actions.
2. **Original master prompt unavailable in repo:** No verbatim Phase 5 master prompt file exists under `docs/`; traceability covers every user-specified gap item and Phase 4.9 carry-over.
3. **Justified deferrals (carried from Phase 4.9):** Offline Ed25519 production signing key ceremony / Authenticode / live feed URL, live GPU % / temps / 3rd-party game FPS (honestly marked `UNSUPPORTED`), `accesskit` (`eframe` 0.30+ upgrade), CurseForge file install / `.zip` export parity, and incremental differential backups.
4. **Minor non-blocking notes:** Switching a mod profile triggers `scan_local_mod_dependencies` synchronously on the UI thread immediately after toggling files (fast for typical packs; can move to `spawn_blocking` if needed). `check_mod_updates_by_hashes` intentionally opens HTTPS download URLs for manual review rather than silently replacing installed mods.

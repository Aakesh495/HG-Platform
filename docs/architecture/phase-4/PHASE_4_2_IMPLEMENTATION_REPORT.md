# Phase 4.2 Implementation Report — Game Library & Detection

## Objective
Extend HG Platform from Minecraft-only installations into a unified Windows game library with additive SQLite schema v4, opt-in read-only local discovery, broken-path detection, and clean-environment external game launching.

## Changes Made
- **`apps/hg-launcher/src/database/migrations.rs`:** Bumped `CURRENT_DB_SCHEMA_VERSION` from `3` to `4` and added `games` table (`UNIQUE(exe_path)`) inside the existing WAL-backed transactional migration with verified backup/rollback.
- **`apps/hg-launcher/src/database/connection.rs`:** Added `list_games`, `upsert_game`, `update_game_status`, `record_game_launch`, and `delete_game`.
- **`apps/hg-launcher/src/services/game_library.rs` (+ `mod.rs`):** Added pure-Rust bounded Steam `libraryfolders.vdf` / `appmanifest_*.acf` parser (`MAX_VDF_BYTES = 512 KiB`), opt-in read-only folder scanner (`MAX_SCAN_DEPTH = 3`, `MAX_SCAN_RESULTS = 200`, skips uninstallers/crash reporters, `follow_links(false)`), `validate_game_exe`, `refresh_game_statuses`, and `launch_external_game` (strips `HG_NATIVE_SESSION_TOKEN`, `HG_MS_CLIENT_ID`, `HG_CURSEFORGE_API_KEY`).
- **`apps/hg-launcher/src/app/state.rs`:** Added `games`, `games_scanning`, `games_error`, `AppEvent::GamesUpdated`, and `AppEvent::GamesScanDone`.
- **`apps/hg-launcher/src/ui/library.rs` (+ `mod.rs`, `profiles.rs`):** Added `Windows Games` sub-tab inside `Game Library` with **+ Add Game...**, **Scan Folder...** (`spawn_blocking`), **Refresh Status**, **Launch**, and **Remove**.

## Tests Added
- `services::game_library::tests::parses_steam_vdf_and_acf_and_rejects_oversized`
- `services::game_library::tests::folder_scan_skips_helpers_and_detects_missing_exe`
- `services::game_library::tests::sqlite_v4_games_crud_roundtrip`

## Verification
- `cargo fmt --all -- --check`: PASS
- `cargo clippy -p hg-launcher --all-targets -- -D warnings`: PASS
- `cargo test -p hg-launcher --lib`: 10 passed, 0 failed
- Zero new crates added to `Cargo.lock`.

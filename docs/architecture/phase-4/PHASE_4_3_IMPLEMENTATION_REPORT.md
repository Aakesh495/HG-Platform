# Phase 4.3 Implementation Report — Mod Management & Profiles

## Objective
Add reversible named mod profiles, SQLite-indexed backup records, and safe staged backup restoration without modifying unrelated files or weakening archive security.

## Changes Made
- **`apps/hg-launcher/src/database/migrations.rs`:** Bumped `CURRENT_DB_SCHEMA_VERSION` from `4` to `5`; added `mod_profiles` and `mod_profile_entries` tables with cascading foreign keys inside the existing WAL transactional migration.
- **`apps/hg-launcher/src/database/connection.rs`:** Added `list_mod_profiles`, `save_mod_profile_with_entries`, `get_mod_profile_entries`, `delete_mod_profile`, `insert_backup_entry`, `list_backup_entries_for_target`, and `delete_backup_entry` (reusing the existing `backups` table).
- **`apps/hg-launcher/src/mod_manager/profiles.rs` (+ `mod.rs`):** Added `ModProfile`, `ModProfileEntry`, `capture_mod_profile_entries`, `apply_mod_profile_entries` (validates `.jar` leaf names, rolls back prior renames on failure), and `restore_backup_archive` (wraps `hg_security::extract_zip_to_staged_and_swap` with `MAX_MRPACK_ENTRIES` / `MAX_MRPACK_TOTAL_BYTES`).
- **`apps/hg-launcher/src/ui/modpacks.rs`:** Indexed newly created backup snapshots in SQLite `backups` and added **Restore Backup...** via `spawn_blocking`.

## Tests Added
- `mod_manager::profiles::tests::captures_and_switches_mod_profiles_safely`
- `mod_manager::profiles::tests::restore_backup_archive_swaps_valid_and_rejects_traversal`
- `mod_manager::profiles::tests::sqlite_v5_mod_profiles_and_backup_index_roundtrip`

## Verification
- `cargo fmt --all -- --check`: PASS
- `cargo clippy -p hg-launcher --all-targets -- -D warnings`: PASS
- `cargo test -p hg-launcher --lib`: 13 passed, 0 failed
- Zero new crates added to `Cargo.lock`.

# Phase 3.5 Implementation Report — Bounded Launcher Concurrency & Game Management

## Objective
Harden launcher concurrency and core game management workflows in `apps/hg-launcher` and replace outdated legacy documentation in the root `README.md`.

## Implementation Summary
1. **Bounded Multiplayer Server Pings (`apps/hg-launcher/src/ui/multiplayer.rs`):**
   - Replaced detached `std::thread::spawn` calls with `spawn_bounded_ping` governed by a shared `tokio::sync::Semaphore` (`MAX_CONCURRENT_SERVER_PINGS = 4`), `tokio::time::timeout` (10s), and `tokio::task::spawn_blocking`.
2. **Modpack Export & Zip-Bomb Guards (`apps/hg-launcher/src/mod_manager/installer.rs`, `mod.rs`):**
   - Added extraction limits (`MAX_MRPACK_ENTRIES = 10_000`, `MAX_MRPACK_ENTRY_BYTES = 128 MiB`, `MAX_MRPACK_TOTAL_BYTES = 512 MiB`) to `import_mrpack`.
   - Added atomic `export_mrpack(inst, output_path)` writing to a `.mrpack.tmp` sibling, syncing to disk, skipping symlinks, and atomically renaming into place.
3. **Atomic Bounded Backup Snapshots (`apps/hg-launcher/src/mod_manager/installer.rs`, `mod.rs`):**
   - Added `create_backup_snapshot(game_dir, backups_dir, label, max_retained)` using temp-file + `sync_all` + rename, pruning only older `hg-backup-*.zip` files so unrelated user files are never deleted.
4. **Launcher UI Integration (`apps/hg-launcher/src/ui/modpacks.rs`):**
   - Added **Export .mrpack...** and **Create Backup Snapshot** actions executed off the UI thread via `tokio::task::spawn_blocking`.
5. **Project Documentation (`README.md`):**
   - Rewrote root `README.md` to accurately describe the active 16-crate Rust workspace, MIT/LGPL licensing boundary, implemented features, and verification commands.

## Files Modified
- `apps/hg-launcher/src/ui/multiplayer.rs`
- `apps/hg-launcher/src/mod_manager/installer.rs`
- `apps/hg-launcher/src/mod_manager/mod.rs`
- `apps/hg-launcher/src/ui/modpacks.rs`
- `README.md`

## Files Created
- `docs/architecture/phase-3/PHASE_3_5_IMPLEMENTATION_REPORT.md`

## Tests Added
- `mod_manager::installer::tests::mrpack_export_and_import_roundtrip_preserves_overrides`
- `mod_manager::installer::tests::backup_snapshot_is_atomic_and_prunes_only_old_hg_backups`

## Verification Results
- `cargo fmt --all -- --check`: PASS
- `cargo clippy -p hg-launcher --all-targets -- -D warnings`: PASS
- `cargo test -p hg-launcher --lib`: 7 passed, 0 failed, 0 ignored
- MIT/LGPL boundary (`cargo tree -p hg-launcher -e normal`): 0 matches for `hg-core`, `hg-performance`, `hg-simd`, or `hg-chunk-store`
- Pre-existing non-blocking local warning: `hg-launcher@1.1.0: winres compile failed: program not found`

## Known Limitations
- Full CurseForge modpack export parity and incremental differential backups are deferred beyond Phase 3.5 per `SUBSYSTEM_ROADMAP.md`.

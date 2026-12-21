# Phase 4.4 Implementation Report — Minecraft Integration Polish

## Objective
Close the Minecraft world backup-to-restore safety loop without modifying working launch pipelines.

## Changes Made
- **`apps/hg-launcher/src/minecraft/world_profiles.rs` (+ `mod.rs`):** Added `restore_world_zip(zip_path, target_world_dir)` wrapping `hg_security::extract_zip_to_staged_and_swap` so corrupt archives, zip-slip traversal entries, and symlink entries leave the existing world intact.
- **`apps/hg-launcher/src/ui/worlds.rs`:** Added **Restore ZIP...** action executed off the UI thread via `tokio::task::spawn_blocking`.

## Tests Added
- `minecraft::world_profiles::tests::world_backup_and_restore_roundtrip`
- `minecraft::world_profiles::tests::world_restore_preserves_existing_on_corrupt_or_traversal_zip`

## Verification
- `cargo fmt --all -- --check`: PASS
- `cargo clippy -p hg-launcher --all-targets -- -D warnings`: PASS
- `cargo test -p hg-launcher --lib`: 15 passed, 0 failed
- Zero new crates added to `Cargo.lock`.

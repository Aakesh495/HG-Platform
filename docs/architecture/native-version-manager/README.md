# HG Platform 2.0 — Native Minecraft Version Manager & Rust Runtime Integration

See [STAGE_A_GAP_ANALYSIS.md](file:///c:/Users/aakes/OneDrive/Desktop/Launcher/docs/architecture/native-version-manager/STAGE_A_GAP_ANALYSIS.md) for the repository audit and Horizon (`horizon-rust/horizon`) comparison.

## Implemented Stages (Zero New External Crates, Strict MIT / LGPL Boundary)

- **Stage B — Compatibility Registry & Version JSON Parser** (`apps/hg-launcher/src/minecraft/native_compat.rs`):
  - `VersionCompatibilityRegistry` registering Minecraft Java Edition `26.3` (`DataVersion = 5023`, `protocol = 777`, `resource_pack_major = 97`).
  - Rejects silent native launch of unsupported versions (`JAVA ONLY`).
  - Strict `parse_mojang_version_json` enforcing HTTPS URLs, valid 40-char hex SHA-1, sizes, and Windows x64 rule filtering.
- **Stages C–E — Isolated Storage, Ownership Gate, Atomic Installer, Verify/Repair/Remove & Pure-Rust Preparation** (`apps/hg-launcher/src/minecraft/native_manager.rs`):
  - Isolated `<root>/HG-Platform-2.0/{versions,prepared,instances}/` tree (never touches `.minecraft` or existing Java launcher data).
  - Ownership gate (`ensure_account_owns_minecraft`) requiring `owns_minecraft == Some(true)` before online Mojang downloads.
  - Concurrent install lock (`InstallGuard`), staging + atomic swap + rollback on error.
  - `reverify_version`, `remove_version`, `list_install_states`, and `build_native_launch_args` (blocks unsupported or corrupt versions).
  - Pure-Rust, zero-JVM `prepare_version_resources` extracting `blockstates/`, `models/block/`, `textures/block/` (`.png` & `.mcmeta`), resolving texture refs, rejecting traversal/zip-slip/oversized entries, reporting multipart & animated entries explicitly, and writing `prepared/<id>/hg-resource-manifest.json` with SHA-1 provenance.
- **Stage F — HG-Launcher UI** (`apps/hg-launcher/src/ui/versions.rs`):
  - Isolated `HG-Platform-2.0/` native storage status card with `Reverify` and `Remove` controls, plus `HG NATIVE 26.3 READY` / `JAVA ONLY` compatibility badges per version row.

## Remaining Explicit Limitations (Before Full Online End-to-End Sign-off)

1. **Online Mojang download E2E test:** Not executed against live Mojang servers in CI (requires a signed-in owning Microsoft account; deterministic tests verify parser, ownership gate, hashing, extraction, corruption detection, and removal).
2. **`hg-native.exe --play-native` CLI wiring:** Argument validation & builder (`build_native_launch_args`) are complete in `hg-launcher`; moving the interactive voxel renderer out of `runtimes/hg-native-bin/examples/minecraft_26_3_native.rs` into the main `hg-native.exe` binary is the next direct integration step (Stage G runtime binary wiring).
3. **Full animated flipbook & multipart blockstate baking:** Currently extracted, hashed, and explicitly listed under `unsupported_entries` in `hg-resource-manifest.json`.
4. **Side-by-side MC Java vs. HG Native benchmark:** Requires a legally installed MC 26.3 Java instance on the same host (not yet run).

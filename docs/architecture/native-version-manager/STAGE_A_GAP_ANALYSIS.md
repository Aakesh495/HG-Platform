# HG Platform 2.0 — Native Minecraft Version Manager & Rust Runtime Integration
## Stage A: Repository Audit, Horizon Workflow Comparison & Architecture Plan

## 1. Existing HG Platform Capabilities (Reused — Not Rewritten)

| Component | Path | Existing Capability |
|---|---|---|
| Mojang Piston Meta v2 client | `apps/hg-launcher/src/minecraft/versions.rs` | `MOJANG_MANIFEST_URL`, `fetch_mojang_manifest`, `evaluate_rules`, `maven_coords_to_path` |
| Verified HTTPS downloader | `crates/hg-network` / `apps/hg-launcher/src/network/mod.rs` | `download_file_verified`, `DownloadSpec`, `HashAlgorithm::Sha1`, `build_http_client` |
| Asset downloader | `apps/hg-launcher/src/minecraft/assets.rs` | Semaphore-bounded concurrent asset download with SHA-1 + size checks |
| Safe native JAR extraction | `apps/hg-launcher/src/minecraft/libraries.rs` | Bounded `128 MiB` ZIP extraction skipping `META-INF/` with `enclosed_name()` |
| Versions catalog UI | `apps/hg-launcher/src/ui/versions.rs` | Search, snapshot toggle, manifest refresh, install button |
| Runtime manager UI | `apps/hg-launcher/src/ui/runtimes.rs` | Out-of-process `HG Native Runtime` vs legacy `Java Runtime` status & logs |
| Pure-Rust MC 26.3 engine | `engines/hg-world/src/mc_world/` | `McWorldLoader`, `validate_world_readonly`, `load_user_resource_pack`, `McRenderChunk`, `McPlayerController`, `McChunkStreamer` |
| Native GPU renderer | `engines/hg-graphics/src/` | `WgpuVoxelRenderer`, 12-tile procedural atlas, translucent pass, stored light modulation |
| Native executable | `runtimes/hg-native-bin/` | Standalone `LGPL-3.0-or-later` `hg-native.exe` (`0` JVM/JNI deps on Windows) |

## 2. Gap Analysis vs. Horizon (`horizon-rust/horizon`) Workflow

| Area | Horizon Public Workflow | HG Platform Current State | Stage |
|---|---|---|---|
| Isolated storage layout | Dedicated `minecraft/` data tree | Legacy Java `versions/`/`libraries/`/`assets/` shared | **Stage C** — isolated `HG-Platform-2.0/{versions,prepared,instances}/` |
| Version compatibility registry | Pinned compatible MC release(s) | All Mojang versions presented equally for Java loaders | **Stage B** — `VersionCompatibilityRegistry` gating native play |
| Install state, verify, repair, rollback | Reuses verified files, streams missing/corrupt | No `metadata.json`/`install-state.json`/atomic staging/rollback/reverify | **Stage C** — atomic staging + `Reverify`/`Repair`/`Remove` |
| JAR & resource preparation | `horizon-prepare` (`--version-json`, `--client-jar`, `--libraries-dir`, `--assets-dir`) | No JAR blockstate/model/texture extractor | **Stage D & E** — pure-Rust safe ZIP extractor + `hg-resource-manifest.json` |
| Ownership gate awareness | Signed-in owning account required for Mojang downloads | Account state exists in `services/accounts.rs` | **Stage C** — enforce verified-account check hook (never bypass) |
| Native Versions UI | Clear native install/prepare/play UX | Targets Java loaders only | **Stage F** — native compatibility badges, `Install`/`Prepare`/`Reverify`/`Repair`/`Remove`/`Play Native` |
| `hg-native.exe` play flow | Direct launch of native Rust client | Live voxel slice is in `examples/minecraft_26_3_native.rs` | **Stage G** — direct native launch handoff from HG-Launcher → `hg-native.exe` |
| Tests, Zero-JVM, CI & Benchmarks | Clean-room Rust, zero bundled Mojang assets | Zero-JVM verified; synthetic `58.1 FPS` live playtest verified | **Stage H** — full automated suite + CI + reproducible benchmark harness |

## 3. MIT / LGPL Architectural Boundary

- **MIT (`crates/hg-platform-core`, `apps/hg-launcher`, `runtimes/hg-native-client`):**
  - Version compatibility registry, manifest parsing, isolated `HG-Platform-2.0/` storage paths, atomic staging/verify/repair/rollback, safe JAR extraction, `hg-resource-manifest.json` generation, and UI.
  - Zero dependencies on `engines/*`.
- **LGPL-3.0-or-later (`runtimes/hg-native-bin`, `engines/*`):**
  - Reads prepared assets from `HG-Platform-2.0/prepared/<version>/hg-resource-manifest.json` and worlds from `HG-Platform-2.0/instances/<name>/saves/`.
  - Zero Java, zero JVM, zero `hg-runtime-java` dependencies.

## 4. Confirmed Blockers

**None.** All required external crates (`reqwest`, `serde`, `serde_json`, `sha1`, `sha2`, `zip`, `flate2`, `image`, `tokio`, `egui`, `wgpu`, `winit`) are already present and locked in `Cargo.lock`.

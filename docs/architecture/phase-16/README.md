# Phase 16 — Minecraft Java Edition 26.3 Native Rendering & Player Systems

## Architecture

Pure-Rust, zero-JVM (`#![forbid(unsafe_code)]`) pipeline linking Phase 15.1 world reading directly into native GPU rendering, player physics, entity tracking, and chunk streaming:

```text
McWorldLoader (read-only MC 26.3, DataVersion 5023)
  → McRenderChunk (preserves biomes, block-state properties, BlockLight/SkyLight)
  → McVisualBlockRegistry (unknown blocks → diagnostic sentinel 11, NEVER silent air)
  → hg-resource (protected procedural atlas registration)
  → build_chunk_mesh_with_light (cross-chunk boundary culling, opaque + transparent passes, stored light)
  → hg-graphics WgpuVoxelRenderer (AMD Radeon / Vulkan, opaque + alpha-blended transparent pipelines)
  → McPlayerController (first-person camera, mouse-look, WASD, gravity, jump, AABB voxel collision)
  → hg-entity::EntityWorld (player component state)
  → McChunkStreamer (conservative distance, dedup, bounded queue, stale-generation rejection)
```

## Key Extensions

- **`engines/hg-graphics` (`voxel_mesh.rs`, `shader.wgsl`, `wgpu_backend.rs`):**
  - Expanded original procedural atlas to `12` `16×16` tiles (`192×16` RGBA8, zero copyrighted textures): added `Water (8)` translucent, `Leaves (9)`, `Glass (10)` translucent, and `Unknown (11)` magenta/black diagnostic checkerboard.
  - Added `VoxelVertex::light: f32` modulated inside `shader.wgsl` from stored `BlockLight`/`SkyLight` (explicit neutral `1.0` when unavailable).
  - Added `ChunkMeshPair { opaque, transparent, truncated }` and `build_chunk_mesh_with_light` with cross-chunk boundary face culling and `MAX_CHUNK_MESH_VERTICES = 262_144`.
  - Added alpha-blended `transparent_pipeline` and multi-chunk GPU mesh store (`upload_chunk_mesh`, `remove_chunk_mesh`, `clear_chunk_meshes`, `render_stats`) inside `WgpuVoxelRenderer`.
- **`engines/hg-world` (`src/mc_world/player.rs`):**
  - `McVisualBlockRegistry`, `McRenderChunk`, `McPlayerController`, `McPlayerInput`, `McPlayerEntityState`, and `McChunkStreamer`.
- **`runtimes/hg-native-bin` (`examples/minecraft_26_3_native.rs`):**
  - Optional `wgpu-render = ["hg-graphics/wgpu-backend"]` feature running the complete end-to-end MC 26.3 pipeline on real GPU hardware (`--verify-gpu`).

## Measured Real GPU Verification (AMD Ryzen 7 5825U / AMD Radeon Vulkan)

`cargo run -p hg-native-bin --example minecraft_26_3_native --features wgpu-render --release --locked -- --verify-gpu`:

- **World Source:** `SYNTHETIC_26_3_2x2` (`DataVersion = 5023`, 4 chunks, load `29,045 µs`)
- **Unknown block preserved:** `{"minecraft:mystery_26_3_block"}` (magenta/black diagnostic tile)
- **GPU Adapter:** `AMD Radeon (TM) Graphics | Backend: Vulkan | Type: IntegratedGpu | Driver: AMD proprietary driver`
- **Geometry:** `GPU Chunks=4 | OpaqueFaces=2394 | TransparentFaces=69 | Vertices=9852`
- **Timings:** `Mesh=1005 µs | Upload=320 µs | Frame avg=3677 µs (~272 FPS eq. incl. readback) | p95=5268 µs | p99=5268 µs`
- **Visual proof:** `unique_colors=1446 | camera_move_changed_pixels=38830` (`320×180`)
- **Player state:** `pos=[16.108116, 0.999904, 14.891884] grounded=true` (crossed chunk seam `x=15.5 → 16.11` cleanly)
- **Result:** `PHASE_16_REAL_GPU_MC_26_3_VERIFICATION=OK`

## Remaining Explicit Limitations

1. **Real Mojang-generated 26.3 world fixture:** `NOT VERIFIED` locally (`HG_MC_26_3_TEST_WORLD` unset). Automated GPU verification ran on an explicit `[SYNTHETIC]` 2×2 multi-chunk MC 26.3 world directory on disk.
2. **Placeholder textures only:** Original procedural `16×16` atlas is used (zero proprietary Minecraft assets bundled). Resource-pack loading is deferred.
3. **Gameplay scope:** Minimal player camera/movement/collision/entity lifecycle only; survival, inventory crafting, mobs, redstone, and dynamic light propagation belong to later phases.
4. **Live window playtest vs automated proof:** Real AMD Radeon Vulkan rendering was verified deterministically via offscreen readback (`--verify-gpu`).

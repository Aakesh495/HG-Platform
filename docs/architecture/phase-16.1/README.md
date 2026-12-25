# Phase 16.1 — Real-World Minecraft 26.3 Validation & Live Playtest

## Status Summary

- **Real Mojang-generated MC 26.3 fixture (`HG_MC_26_3_TEST_WORLD`):** **`NOT VERIFIED`** (environment variable unset; zero proprietary assets or worlds bundled).
- **Read-only SHA-256 validator (`validate_world_readonly`):** Implemented & verified on synthetic Overworld + Nether + End world layout.
- **User-supplied resource-pack loader (`resource_pack.rs`):** Implemented & verified for both directories and `.zip` archives with path-traversal, zip-slip, symlink, entry-count, file-size, and PNG-dimension guards, preserving procedural fallback tiles for missing/corrupt textures.
- **Interactive native `winit` live-window playtest (`--live-window` & `--verify-window-smoke <N>`):** Implemented & executed against real Windows 11 + AMD Radeon (TM) Graphics (Vulkan) swapchain presentation, reported separately from offscreen readback benchmarks.
- **Zero-JVM guarantee:** Confirmed clean across native engines, `hg-native-bin --features wgpu-render`, and `hg-world`.

## Measured Live-Window Presentation (Windows 11 / AMD Radeon Vulkan, VSync `Fifo`)

`cargo run -p hg-native-bin --example minecraft_26_3_native --features wgpu-render --release --locked -- --verify-window-smoke 30` (explicit `[SYNTHETIC]` 2×2 MC 26.3 world — **separate** from offscreen readback benchmarks):

- **GPU Adapter:** `AMD Radeon (TM) Graphics | Backend: Vulkan | Type: IntegratedGpu`
- **Geometry:** `Chunks=4 | OpaqueFaces=2394 | TransparentFaces=69 | Vertices=9852`
- **Live Swapchain Results:** `frames=30 | resizes=3 | avg=15888 µs | p95=18030 µs | p99=18691 µs | fps_eq=62.9`
- **Player State:** `pos=[17.435938, 0.9999062, 13.917139] grounded=true` (crossed chunk seam cleanly)
- **Read-Only Validator (`--validate-world`):** `isMc263=true | regionLayout=namespaced26_3 | filesHashed=2 | readOnlyIntegrityVerified=true`

## Running Against a Legal Disposable MC 26.3 World Copy

```powershell
$env:HG_MC_26_3_TEST_WORLD = "<path-to-disposable-copy>"
cargo run -p hg-native-bin --example minecraft_26_3_native --features wgpu-render --release --locked -- --validate-world
cargo run -p hg-native-bin --example minecraft_26_3_native --features wgpu-render --release --locked -- --live-window
# Optional user-supplied legal resource pack:
cargo run -p hg-native-bin --example minecraft_26_3_native --features wgpu-render --release --locked -- --live-window --resource-pack "<path-to-pack.zip>"
```

## Remaining Limitations

1. Real Mojang-generated Minecraft 26.3 world fixture remains **`NOT VERIFIED`** until supplied via `HG_MC_26_3_TEST_WORLD`.
2. User resource-pack loader currently maps `11` core block texture paths into the `12`-tile procedural atlas (`Unknown = 11` reserved for diagnostic checkerboard); full blockstate/model JSON resolution and animated flipbooks are deferred.
3. Live-window test verified automated swapchain presentation (`--verify-window-smoke`); extended manual human playtest across real world terrain remains recommended once a legal fixture is supplied.

# HG Platform — Engine Reuse Matrix

> **Phase 0 Read-Only Analysis** | Classification legend: `REUSE` / `ADAPT` / `REFERENCE` / `NEW`

| HG Engine | Candidate External Capabilities | Existing HG Code | Reusable Components | Missing Components | Integration Difficulty |
|---|---|---|---|---|---|
| **1. HG Core Engine** | Simulation primitives, zero-dep portable SIMD, thread priority/allocator layer, stack reservation | `src/core/cache.rs`, `src/utils/logging.rs`, `src/main.rs` panic hook | `REUSE` TTL cache, crash hook, SIMD design; `ADAPT` thread/allocator primitives | Unified fixed-tick loop, task graph, runtime trait, workspace crate boundaries | **Medium** |
| **2. HG Graphics Engine** | `wgpu 31` renderer, 47 WGSL shaders, culling/occlusion/LOD, DX12 DXC selector, shader manifest | `src/skin_manager/preview.rs` (skin mesh only) | `ADAPT` DXC iGPU selection, culling/meshing concepts; `REUSE` skin UV normalization | Decoupled HG render graph, iGPU bandwidth presets, z-buffer asset viewer | **High** |
| **3. HG World Engine** | Paletted storage, worldgen, NBT/region I/O, opaque sector-store VFS, delta chunk codec | `src/minecraft/world_profiles.rs` (`parse_level_dat` only) | `REUSE` opaque chunk VFS design; `ADAPT` paletted LZ4 storage & codec | Independent block registry, non-legacy world format, streaming scheduler | **High** |
| **4. HG Physics Engine** | Voxel collision shapes, swept AABB movement, player travel rules | None | `ADAPT` swept-box voxel collision & tick ordering | Clean physics crate decoupled from monolithic game state | **Medium–High** |
| **5. HG Entity Engine** | Mob AI/goals/brains, navigation, pathfinding, animation, persistence | `src/skin_manager/preview.rs` rig math; DB profile models | `REFERENCE` AI/pathfinding & rig concepts | True Archetype ECS (`bevy_ecs`/`hecs`), data-oriented component storage | **High** |
| **6. HG Resource Engine** | Model/atlas baking, pack format parsers, pure-Rust image decoders | `src/network/mod.rs`, `src/security/mod.rs`, `src/app/configuration.rs` | `REUSE` verified downloader, zip-slip guard, atomic config manager; `ADAPT` pack decoders | Unified VFS, refcounted async asset handles, `notify` hot-reload watcher | **Medium** |
| **7. HG Audio Engine** | `cpal` + `symphonia` custom mixer, voice FX, streaming threads, HRTF data | None | `ADAPT` mixer architecture & Ogg/Vorbis streaming (`cpal` + `symphonia`) | Decoupled sound bank registry, licensing review for HRTF dataset | **Medium** |
| **8. HG Networking Engine** | TCP codec/crypto, LAN hub, server supervisor, encrypted invite/relay, MCP | `src/network/mod.rs` HTTP client; blocking SLP ping | `REUSE` HTTP downloader & MCP concepts; `ADAPT` server supervisor & relay | QUIC/UDP real-time transport (`quinn`/`renet`), async SLP ping | **Medium–High** |
| **9. HG Mod Engine** | Content packages, generated hook/host API, runtime subscribers, `wasmtime` WASM host | `src/mod_manager/*` (Java mods only) | `ADAPT` WASM sandbox host & content-package validation; keep Java mod manager separate | HG-native capability permission model, signing keys, unified mod registry | **High** |
| **10. HG Scripting Engine** | `wasmtime` guest runtime (Cranelift/Pulley) | None | `ADAPT` WASM sandbox with fuel/memory caps | Optional lightweight text scripting VM (e.g., Rhai/Luau) & hot-reload API | **Medium–High** |
| **11. HG UI Engine** | In-game HUD kit, input/gamepad abstraction, theme tokens, narrator | `src/ui/*` (`egui 0.29` launcher shell, 12 tabs) | `REUSE` entire HG `egui` shell UI; `ADAPT` gamepad/input separation | IPC bridge between `hg-shell` and `hg-runtime-native`; dedicated in-game HUD | **Low–Medium** |
| **12. HG Performance Engine** | OS/HW probe, protobuf capture format, capture CLI, alloc census | `src/core/hardware.rs`, `src/core/optimization.rs`, `LaunchTimings` | `REUSE` HW probe, launch timings, diagnostic log; `ADAPT` capture format & alloc tracking | Real GPU timestamp spans, frame-time histograms, remove synthetic benchmark score | **Low–Medium** |

## Summary Takeaways

- **Lowest friction wins:** HG Performance Engine, HG UI Engine shell, HG Resource Engine downloader/security base, and HG Core utilities.
- **Highest engineering effort:** HG Graphics Engine decoupling, HG World Engine decoupling, HG Entity Engine (modern ECS), and HG Mod Engine ABI stabilization.
- **Do not merge monolithically:** The evaluated native baseline's largest client crate contains thousands of source files and tens of internal crate edges; treating it as a **separate executable runtime** first avoids destabilizing HG Launcher.

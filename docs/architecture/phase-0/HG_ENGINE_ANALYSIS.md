# HG Platform — 12-Engine Architectural Analysis

> **Phase 0 Read-Only Analysis** | Branding: Exclusive HG Platform Terminology

This document defines the architectural target, evaluated reusable capabilities, existing HG foundations, and engineering gaps for all 12 engines planned under **HG Native Runtime**.

---

## 1. HG Core Engine (`hg-core`)

- **Target Scope:** Fixed-timestep loop, tick scheduler, task graph/thread pools, event dispatch, runtime lifecycle, simulation primitives, portable SIMD, allocator policy.
- **Evaluated Capabilities:** Deterministic simulation primitives, zero-dependency portable SIMD dispatch (`AVX-512F`, `AVX2`, `SSE4.1`, `SSE2`, `NEON`, `WASM SIMD128`, scalar fallback), custom thread-priority/allocator layer (including `mimalloc` option), guest stack reservation, and an integrated-server-thread single-player architecture.
- **Existing HG Code:** In-memory TTL cache, `tokio` async runtime, minimal `rayon` usage, crash panic hook, ring-buffer logger.
- **Gaps:** No standalone fixed-timestep game loop, ECS-aligned scheduler, or clean runtime trait abstraction in the current HG codebase.

## 2. HG Graphics Engine (`hg-graphics`)

- **Target Scope:** `wgpu` device/swapchain abstraction, render graph, WGSL shaders, Vulkan & DX12 backends, camera math, frustum/occlusion culling, chunk meshing, texture arrays, GPU memory management, frame pacing, HDR.
- **Evaluated Capabilities:** Production `wgpu` renderer with ~47 WGSL shaders, camera-relative rendering precision, frustum & occlusion culling modules, translucency sorting, chunk mesh uploading, LOD module, frame-timing telemetry, HDR metadata helper, shader-pack manifest & translation pipeline, and automatic **DXC selection on DirectX 12 integrated GPUs** (falling back cleanly to FXC when absent).
- **Existing HG Code:** `egui`/`eframe` shell UI and a CPU-projected 12-box `egui::Mesh` skin preview renderer (approx. 144 triangles, no z-buffer or GPU vertex buffers).
- **Gaps:** Full decoupling from upstream gameplay types; HG-owned render-graph interface; tuning default passes for integrated-GPU memory bandwidth.

## 3. HG World Engine (`hg-world`)

- **Target Scope:** Chunk storage, world/terrain generation, block registry, serialization, lighting, chunk streaming, LOD, region storage.
- **Evaluated Capabilities:** Paletted chunk storage, world generation pipeline (structures, carvers, density functions), server-side block behavior & ticking, region files & NBT, pluggable opaque sector-store VFS (`chunk-store`), delta/native chunk codec design, and LZ4 compression.
- **Existing HG Code:** Minimal read-only gzipped NBT header scanner (`parse_level_dat`) extracting 3 metadata fields plus ZIP world backups.
- **Gaps:** Full chunk engine, procedural terrain, lighting propagation, and LOD persistence are completely new to HG Launcher.

## 4. HG Physics Engine (`hg-physics`)

- **Target Scope:** Voxel AABB collision, swept motion, gravity, player movement, raycasting, fixed-tick simulation.
- **Evaluated Capabilities:** Collision shape queries, entity movement, player travel (climbing, swimming, ground), fixed-tick simulation ordering verified against reference behavior.
- **Existing HG Code:** None.
- **Gaps:** Entire physics engine must be integrated as a clean, decoupled HG library boundary without dragging in full gameplay logic.

## 5. HG Entity Engine (`hg-entity`)

- **Target Scope:** Entity lifecycle, component storage, entity synchronization, skeletal/procedural animation, AI, pathfinding.
- **Evaluated Capabilities:** Rich creature/mob movement, goal/brain AI systems, navigation/pathfinding, spawning rules, procedural animations, and entity tracking/persistence. **Notable limitation:** Uses struct-based monolithic state rather than a modern general-purpose Archetype ECS (such as `bevy_ecs` or `hecs`).
- **Existing HG Code:** Static 6-part humanoid rig math in the skin previewer and profile database structs.
- **Gaps:** True data-oriented ECS layer if HG Platform targets non-legacy original games alongside voxel parity.

## 6. HG Resource Engine (`hg-resource`)

- **Target Scope:** Asset loading, texture/model decoding, caching, streaming, typed handles, hot reloading, pack layering.
- **Evaluated Capabilities:** Block-state/item model baking, texture atlases, resource pack layering, OptiFine/Polytone-compatible pack format parsers, pure-Rust WebP/JPEG/PNG decoding, and local resource preparation tools.
- **Existing HG Code:** Resumable hash-verified downloader, zip-slip-safe archive extractor, mtime-validated metadata cache, `egui` texture caches.
- **Gaps:** Unified virtual filesystem (VFS), refcounted async streaming handles, hot-reload watcher integration (`notify` is declared in `Cargo.toml` but currently unused).

## 7. HG Audio Engine (`hg-audio`)

- **Target Scope:** Audio backend, 3D spatial audio, voice mixing, streaming music/SFX, environmental reverb/muffling.
- **Evaluated Capabilities:** Custom mixer built directly over `cpal` + `symphonia` (Ogg/Vorbis), per-voice gain/pitch gliding, linear distance attenuation, HRTF binaural spatialization (separate licensing note applies), streaming worker threads, and basic reverb/muffle FX.
- **Existing HG Code:** None (no audio dependencies in HG Launcher).
- **Gaps:** Entire audio subsystem is new to HG; must decouple voice mixer cleanly from external gameplay sound registries and confirm third-party HRTF dataset license compliance before reuse.

## 8. HG Networking Engine (`hg-network`)

- **Target Scope:** Client-server transport, packet codecs, encryption, compression, world/entity sync, LAN discovery, relay/friends tunneling, dedicated server supervision.
- **Evaluated Capabilities:** Full TCP game protocol codec/framing/encryption (AES/X25519/HKDF/HMAC), LAN host hub with chunk/entity tracking, dedicated server supervisor, anticheat/antidupe modules, encrypted invite/relay crate, and Model Context Protocol (MCP) JSON-RPC helper.
- **Existing HG Code:** Shared `reqwest` HTTP/HTTPS REST client and a blocking TCP Server List Ping helper.
- **Gaps:** Real-time UDP/QUIC transport for future original HG multiplayer titles; async SLP replacement in HG Launcher.

## 9. HG Mod Engine (`hg-mod`)

- **Target Scope:** Mod API, content-only packages, native/WASM plugin loading, dependency resolution, capability permissions, mod lifecycle.
- **Evaluated Capabilities:** Multi-tier architecture separating content packages (no code), typed generated hook/host API, engine-independent runtime subscriber storage, **WebAssembly mod runtime (`wasmtime` + `wasmparser`)** with sandboxing boundaries, and optional native mod support.
- **Existing HG Code:** External Minecraft Java mod management (Modrinth/CurseForge search, `.mrpack` import, JAR inspection, basic static security checks).
- **Gaps:** Complete separation between **Java mods** (confined to HG Java Runtime) and **HG native/WASM mods** (HG Mod Engine).

## 10. HG Scripting Engine (`hg-scripting`)

- **Target Scope:** Embedded scripting VM, sandboxing, runtime permissions, hot reload, CPU/memory limits.
- **Evaluated Capabilities:** WebAssembly execution (`wasmtime` with Cranelift/Pulley) provides a strong sandboxed guest execution target, though no lightweight high-level text scripting VM (e.g., Luau/Rhai) is built in.
- **Existing HG Code:** None.
- **Gaps:** Decide whether WASM guests alone satisfy scripting needs or whether an embedded scripting language should be added later.

## 11. HG UI Engine (`hg-ui`)

- **Target Scope:** Platform launcher shell, in-game HUD, menus, input/controller handling, clean separation between shell UI and runtime UI.
- **Evaluated Capabilities:** Dedicated in-game HUD kit, menus, controller glyph mapping, input abstraction, narrator crate, and theme tokens crate. Notably, the evaluated upstream launcher itself is built as a **separate process** using a retained-mode GPU UI framework (`gpui-fast`), cleanly decoupled from the game renderer.
- **Existing HG Code:** Complete `egui 0.29` launcher shell (`12` primary tabs, custom dark theme, live launch status pills, adaptive repaint throttling, automated 13-screen UI tour).
- **Gaps:** Formal IPC contract between `hg-shell` and `hg-runtime-native`; keeping launcher UI strictly out of the hot in-game render loop.

## 12. HG Performance Engine (`hg-performance`)

- **Target Scope:** CPU/GPU profiling, frame-time metrics (p50/p95/p99/1% low), memory/allocation tracking, chunk/render benchmarks, telemetry.
- **Evaluated Capabilities:** OS/hardware probe crate, dedicated compressed protobuf capture format with streaming writer, offline capture analyzer CLI, allocation census/owner allocator hooks, and benchmark report crate.
- **Existing HG Code:** Fast Windows registry + `sysinfo` hardware probe, live CPU/RAM/process sampler, 3D skin preview frame timer, 12-stage instrumented Java launch timer (`LaunchTimings`), and persistent diagnostic log file.
- **Gaps:** Real GPU timestamp profiling & frame-time percentile histograms inside HG Native Runtime; replacing the synthetic CPU-score formula in HG Launcher's existing native benchmark helper so only measured frame/compute metrics are reported.

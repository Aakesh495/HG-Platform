# HG Platform — Target Cargo Workspace Architecture

> **Phase 0 Read-Only Analysis** | Proposed Blueprint Only — No Crates Created Yet

## 1. Design Goals

1. **Zero regression to HG Launcher / Minecraft Java Edition.**
2. **Clean process & licensing separation** between the launcher shell, HG Java Runtime, and HG Native Runtime.
3. **Incremental build speed:** editing launcher UI never recompiles the 3D engine or shaders; editing engine rendering never breaks Java launching.
4. **Clear crate dependency DAG** with zero circular dependencies and minimal `unsafe` confined to audited leaf crates.

## 2. Proposed Multi-Crate Workspace Layout

```text
hg-platform/
├── Cargo.toml                  # Workspace root (resolver = "2")
├── crates/
│   ├── hg-platform-core/       # Shared: security, network, config, cache, hw-probe, logging, identity traits
│   ├── hg-runtime-manager/     # Runtime trait, process supervisor, IPC framing, lifecycle & launch timings
│   ├── hg-runtime-java/        # Extracted Java launcher, Java detection, loader installers, JVM memory, Game Doctor, Java mod manager
│   ├── hg-shell/               # Thin egui desktop launcher UI (dispatches solely via hg-runtime-manager)
│   │
│   └── # --- Separate Workspace or Excluded Sub-Workspace (LGPL/engine isolation) ---
│       native-runtime/
│       ├── hg-native-bin/      # Standalone HG Native Runtime executable (IPC client/server)
│       ├── hg-core/            # Fixed-tick loop, scheduler, SIMD, events, runtime lifecycle
│       ├── hg-graphics/        # wgpu device, render graph, WGSL shaders, culling, DXC selector
│       ├── hg-world/           # Chunks, palettes, worldgen, VFS sector store, lighting, LOD
│       ├── hg-physics/         # Voxel collision, swept AABB, movement, raycasting
│       ├── hg-entity/          # ECS / entity lifecycle, AI, pathfinding, animation
│       ├── hg-resource/        # VFS, async asset handles, model/atlas baking, hot-reload
│       ├── hg-audio/           # cpal/symphonia mixer, spatial audio, streaming FX
│       ├── hg-network/         # Real-time transport, packet codecs, relay, dedicated server
│       ├── hg-mod/             # Content packages, typed hook API, WASM sandbox host
│       ├── hg-scripting/       # Sandboxed scripting VM / WASM guest bindings
│       ├── hg-ui/              # In-game HUD, menus, controller/input layer
│       └── hg-performance/     # CPU/GPU spans, frame-time histograms, capture format, alloc tracking
```

## 3. Dependency Boundaries

```text
hg-shell (egui)
   └── hg-runtime-manager
          ├── hg-runtime-java ────► hg-platform-core
          │      (spawns javaw.exe)
          └── hg-native-client ───► hg-platform-core
                 (spawns hg-native.exe over local IPC)

hg-native.exe (separate workspace/toolchain/license envelope)
   └── hg-core / hg-graphics / hg-world / hg-physics / hg-entity /
       hg-resource / hg-audio / hg-network / hg-mod / hg-scripting /
       hg-ui / hg-performance
```

**Why two Cargo workspaces (Platform vs. Native Runtime)?**

- Eliminates `wgpu` version conflicts (`eframe 0.29` / `wgpu 22` vs. engine `wgpu 31`).
- Eliminates Rust `edition = 2021` vs. `2024` and `windows-sys` version unification churn.
- Preserves clean **license separation** (`MIT` platform shell vs. any `LGPL-3.0-or-later` runtime components).
- Keeps `hg-shell` fast to compile and lightweight (`~16 MB`).

## 4. Runtime Communication Contract (IPC)

- **Transport:** Local named pipe on Windows (Unix domain socket on POSIX) or structured JSON-RPC / length-prefixed binary frames over stdio.
- **Messages (Shell → Runtime):** `Start { profile, auth_session, resource_dir, gpu_pref }`, `Pause`, `RequestShutdown`, `QueryMetrics`.
- **Messages (Runtime → Shell):** `Stage { label, progress }`, `Ready`, `Telemetry { fps, p99_ms, rss_mb, gpu_name }`, `Warning`, `FatalError { code, summary, log_path }`, `Exited { code }`.
- **Backpressure:** Bounded ring/channels on both sides so heavy log output cannot exhaust launcher memory.

## 5. Threading, Ownership & Error Handling

- **Threading model:**
  - `hg-shell`: UI thread + shared `tokio` async I/O runtime + single persistent telemetry worker thread.
  - `hg-runtime-java`: out-of-process `javaw.exe` + 2 bounded pipe-drain threads.
  - `hg-native.exe`: main/render thread + fixed-tick simulation thread + bounded `rayon`/worker pool (chunk gen, meshing, audio stream, asset decode).
- **Memory & data ownership:** Immutable read-only shared resource tables (`Arc<Resources>`); chunk/mesh ownership transferred via bounded channels; zero shared mutable globals across engines.
- **Error handling:** `thiserror` typed error enums at every crate boundary; `anyhow` reserved for binary entrypoints and CLI/UI formatting.

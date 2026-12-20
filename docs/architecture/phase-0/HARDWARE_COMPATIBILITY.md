# HG Platform — Hardware Compatibility & Performance Analysis

> **Phase 0 Read-Only Analysis** | Reference Target: Mobile x86_64 APU (Windows 11)

## 1. Target Hardware Profile

| Component | Specification | Architectural Implication |
|---|---|---|
| **CPU** | AMD Ryzen 7 5825U (8 Cores / 16 Threads, Zen 3, low-wattage mobile TDP) | High burst multi-core; sustained TDP budget must be protected from idle polling or spin loops. |
| **Memory** | 16 GB DDR4 (shared with integrated GPU) | Effective OS + UMA + game budget is ~13–14 GB. Memory-conscious allocators and compact data structures are critical. |
| **GPU** | Integrated AMD Radeon Graphics (shared system RAM bandwidth) | **Bandwidth-bound & ALU-constrained.** Overdraw, unculled geometry, redundant fullscreen passes, and large uncompressed textures directly hurt FPS. |
| **OS** | Windows 11 (x86_64) | DirectX 12 and Vulkan are preferred over OpenGL for low driver draw-call overhead. |
| **Storage** | NVMe SSD | Strong random-read IOPS and sequential throughput for fast asset streaming, WAL writes, and region paging. |

## 2. Launcher Shell Footprint (Measured Baseline)

- Current native Rust launcher binary: `16.86 MB` (`opt-level = 3`, `lto = "thin"`, `strip = "symbols"`), ~5.5x smaller than the archived legacy Electron binary (`92.99 MB`).
- Adaptive repaint policy (`100 ms` booting, `200 ms` active, `2 s` idle, paused when minimized) preserves CPU/thermal headroom when Java or Native games are running.
- **Improvement needed:** Replace per-poll `System::new_all()` + `120 ms` sleep telemetry with a persistent `System` handle, and replace line-by-line file opens in diagnostic logging with a buffered async sink.

## 3. HG Native Runtime Graphics Guidance (AMD Integrated GPU)

| Technique | Benefit on Target APU | Priority |
|---|---|---|
| **DirectX 12 + DXC Compiler (`dxcompiler.dll`)** | Verified significant FPS/GPU-time uplift on integrated GPUs vs. legacy FXC Shader Model 5.1 compilation. Keep FXC fallback if DLL is absent. | **High** |
| **Vulkan Backend Option** | Alternative low-overhead backend for driver compatibility and Linux parity. | **High** |
| **Aggressive Culling (Frustum + Occlusion)** | Cuts wasted vertex and fragment work over shared DDR4 memory bus. | **High** |
| **Compact Packed Vertices & Greedy Meshing** | Reduces VRAM/UMA footprint and memory bandwidth pressure. | **High** |
| **Dynamic Resolution & View-Distance Scaling** | Protects smooth frame pacing on 15W–25W mobile thermal throttling. | **Medium** |
| **Defer Heavy Post-Processing / Ray Queries** | Keep off by default on integrated GPUs; expose as opt-in quality tiers. | **High** |
| **Portable SIMD (`AVX2` / `SSE4.1`)** | Zen 3 supports `AVX2` + `FMA`; accelerates chunk meshing, noise generation, and math without requiring `unsafe` in engine crates. | **Medium** |

## 4. Memory Allocation Guidance

- **HG Java Runtime:** Keep current heap clamping (`4 GB` vanilla / `6 GB` modded defaults on 16 GB RAM) to leave safe headroom for Windows 11, iGPU UMA, and native graphics buffers.
- **HG Native Runtime:** Target `< 1.5–3.0 GB` RSS for typical play sessions using compressed paletted chunks, bounded worker thread pools (`6–12` compute threads on 8C/16T), and optional `mimalloc` (noting system-allocator requirements if dynamically loading native Rust DLL plugins).

## 5. Toolchain Note on Reference Machine

- Local Rust compiler: `rustc 1.100.1` (`stable-x86_64-pc-windows-gnu`).
- Meets modern Rust edition `2024` / MSRV `1.95` requirements.
- **Action for Phase 1:** Validate MSVC toolchain availability (`x86_64-pc-windows-msvc` + Windows SDK) before building native runtime components that rely on MSVC-oriented allocator patches, Windows manifests (`mt.exe`), or DXC packaging.

# HG Platform — Phase 0 Executive Summary

> **Status:** Phase 0 Architecture Audit Complete (Read-Only Analysis — No Implementation Started)
> **Product Identity:** HG Platform / HG Launcher / HG Native Runtime

## 1. Objective

Phase 0 evaluates evolving **HG Launcher** (`v1.1.0`, native Rust) into the **HG Platform** — an independent Rust-based gaming platform hosting two isolated runtimes:

1. **HG Java Runtime** — preserves the existing Minecraft: Java Edition launcher (Vanilla, Fabric, Quilt, Forge, NeoForge) unchanged in user-facing behavior.
2. **HG Native Runtime** — future native Rust gaming runtime structured around 12 modular HG engines.

An external open-source Rust voxel engine baseline was evaluated solely for architectural feasibility, modular reuse potential, hardware fit, and open-source licensing compliance. All product branding, UI, runtime identities, executable names, and namespaces in HG Platform remain exclusively **HG**, while all legally required third-party notices, licenses, and attributions will be preserved in full wherever any third-party code is actually adopted.

## 2. Key Verified Findings

| Dimension | Finding |
|---|---|
| **Existing HG Launcher** | Single-crate Rust monolith (`edition = 2021`, `58` source files, `16,469` lines, `16.86 MB` release binary). Strong security primitives, SQLite migrations, verified downloads, and out-of-process Java launching. Main constraint: central state container couples UI, persistence, networking, and launch orchestration. |
| **Evaluated Native Baseline** | Mature multi-crate Rust workspace (`edition = 2024`, MSRV `1.95`, `86+` internal crates, `wgpu` rendering pipeline, fixed-tick server/client split, WebAssembly mod runtime, SIMD abstraction, and comprehensive automated tests). |
| **Toolchain Compatibility** | Local development toolchain is `rustc 1.100.1` (`stable-x86_64-pc-windows-gnu`), which meets the MSRV requirement (`1.95`). However, native engine builds on Windows rely heavily on MSVC toolchain assumptions and custom allocator / manifest tooling. |
| **Dependency Divergence** | Direct workspace merging has high friction today: `eframe 0.29` / `wgpu 22.1` / `windows-sys 0.59` / `zip 2.2` vs. the evaluated native baseline's patched `wgpu 31.0.1` / `naga 31.0.1` / `windows-sys 0.61` / `zip 9.1.3`. |
| **Licensing Impact** | The evaluated upstream foundation is **LGPL-3.0-or-later** (with earlier pre-transition code under MIT and multiple separately licensed third-party components). Static linking into a single closed binary would trigger LGPL relinking/source obligations. Process separation cleanly isolates licensing boundaries. |
| **Hardware Fit** | Well-suited to an 8-core/16-thread mobile Ryzen APU (16 GB shared DDR4, integrated Radeon Graphics, Windows 11, NVMe SSD) provided dynamic shader compilation (DXC on DirectX 12 integrated GPUs) and low-bandwidth voxel rendering defaults are enabled. |

## 3. Recommended Strategy

**Option C — Hybrid Strategy (Independent Executable First, Selective Crate Integration Later):**

1. **Keep HG Launcher and HG Java Runtime independent** inside a decoupled Cargo workspace (`hg-shell`, `hg-platform-core`, `hg-runtime-manager`, `hg-runtime-java`).
2. **Launch HG Native Runtime as a separate executable** managed by `hg-runtime-manager` over versioned local IPC.
3. **Avoid forcing a monolithic merge** of incompatible `wgpu` / `edition` / `LGPL-3.0-or-later` dependency trees into the launcher executable.
4. **Selectively extract or adapt** only clean, isolated libraries (e.g., portable SIMD, VFS chunk storage, protobuf telemetry format) as HG engine modules mature.

## 4. Document Index

- [HG_ENGINE_ANALYSIS.md](./HG_ENGINE_ANALYSIS.md) — Architectural evaluation of all 12 HG engines.
- [ENGINE_REUSE_MATRIX.md](./ENGINE_REUSE_MATRIX.md) — Component-by-component reuse and gap matrix.
- [HG_CODE_REUSE_ANALYSIS.md](./HG_CODE_REUSE_ANALYSIS.md) — Reuse classification of existing HG Launcher modules.
- [JAVA_RUNTIME_ISOLATION.md](./JAVA_RUNTIME_ISOLATION.md) — Process, storage, and service isolation for Minecraft Java.
- [HARDWARE_COMPATIBILITY.md](./HARDWARE_COMPATIBILITY.md) — Target APU/iGPU/RAM/SSD evaluation.
- [LICENSING_COMPLIANCE.md](./LICENSING_COMPLIANCE.md) — Open-source licensing obligations and provenance policy.
- [HG_TARGET_ARCHITECTURE.md](./HG_TARGET_ARCHITECTURE.md) — Proposed multi-crate HG Platform workspace.
- [TECHNICAL_RISKS.md](./TECHNICAL_RISKS.md) — Prioritized risk register and mitigations.
- [PHASE_1_READINESS.md](./PHASE_1_READINESS.md) — Entry criteria and recommended Phase 1 roadmap.

## 5. Strict Phase 0 Compliance

No source code, `Cargo.toml`, `Cargo.lock`, databases, user data, or release binaries were modified during Phase 0.

# HG Platform — Phase 1 Architecture

## Overview

Phase 1 transforms HG Launcher (`v1.1.0`) from a single-crate Rust application into a modular **11-member Cargo workspace** separating shared platform foundations, runtime lifecycle management, the isolated Minecraft Java Runtime, and the standalone **HG Native Runtime** (`hg-native.exe`).

## Workspace Layout

```text
HG-Platform/
├── Cargo.toml                      # Root virtual workspace (resolver = "2")
├── apps/
│   └── hg-launcher/                # Desktop shell (HG-Launcher-Rust.exe, egui 0.29)
├── crates/
│   ├── hg-platform-core/           # Identity, PlatformPaths, PlatformConfig, TtlCache, PlatformError
│   ├── hg-security/                # DPAPI/AES SecretProtector, hashes, path/zip-slip guards, URL allowlist, cached redact_secrets
│   ├── hg-logging/                 # Bounded MemoryLogStore, tracing init, 5 MiB size-rotated file logger
│   ├── hg-network/                 # reqwest HTTP client, resumable hash-verified downloader, DownloadProgress
│   ├── hg-hardware/                # Fast/full HW detection, GPU classification, persistent TelemetrySampler
│   ├── hg-ipc/                     # Protocol v1 length-prefixed JSON framing over local Windows Named Pipes
│   ├── hg-runtime-api/             # Versioned GameRuntime trait, RuntimeState state machine, health & errors
│   └── hg-runtime-manager/         # Multi-runtime registry, discovery, start/stop, crash isolation, bounded logs
├── runtimes/
│   ├── hg-runtime-java/            # JavaRuntimeAdapter implementing GameRuntime + portable classpath helper
│   └── hg-runtime-native/          # Standalone hg-native.exe + NativeRuntimeAdapter IPC client
└── docs/
    ├── architecture/
    ├── development/
    └── licensing/
```

## Key Architectural Principles

1. **Zero Regression to Minecraft Java:** Existing `hg-launcher.db`, `minecraft/`, `runtimes/`, `instances/`, accounts, mods, worlds, and skins remain in place untouched.
2. **Process Isolation:** Both `javaw.exe` and `hg-native.exe` execute as separate OS child processes. A crash or launch failure in one runtime cannot crash `HG-Launcher-Rust.exe` or affect any other runtime.
3. **Single Source of Truth:** Shared security, networking, logging, hardware, and caching live in dedicated workspace crates and are re-exported cleanly into `hg-launcher` without code duplication.
4. **Phase Boundary Discipline:** Phase 1 delivers the platform foundation and IPC-enabled native runtime executable. Full 3D rendering, voxel worldgen, physics, ECS, audio, multiplayer gameplay, and scripting belong to later phases.

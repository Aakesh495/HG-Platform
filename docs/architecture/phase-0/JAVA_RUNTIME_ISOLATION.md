# HG Platform — Java Runtime Isolation Strategy

> **Phase 0 Read-Only Analysis** | Goal: 100% Independent Minecraft: Java Edition Coexistence

## 1. Isolation Principle

**HG Java Runtime** (`hg-runtime-java`) and **HG Native Runtime** (`hg-runtime-native`) must operate as **strictly isolated out-of-process runtimes** coordinated by a thin **HG Runtime Manager** (`hg-runtime-manager`). Neither runtime may share heap memory, GPU devices, mod folders, asset formats, or hot-loop database locks.

## 2. Shared Platform Services vs. Runtime-Specific Services

| Layer | Shared Platform Services (`hg-platform-core` / `hg-runtime-manager`) | HG Java Runtime Only (`hg-runtime-java`) | HG Native Runtime Only (`hg-runtime-native`) |
|---|---|---|---|
| **Identity & Auth** | Profile metadata, active account selection, OS secret storage | Microsoft OAuth → XBL → XSTS → MC Services token exchange, Mojang offline v3 UUID | Native HG platform identity/session tokens (never reuse Java OAuth app IDs) |
| **Storage & Config** | Atomic config helper, SQLite core tables (`settings`, `notifications`, `accounts`) | `minecraft/versions`, `minecraft/libraries`, `minecraft/assets`, `instances/<id>`, `runtimes/temurin-*` | `native/runtimes/<ver>`, `native/worlds`, `native/resources`, `native/mods` |
| **Networking** | Shared HTTP client, resumable hash-verified downloader, URL policy | Mojang/Fabric/Quilt/Forge/NeoForge APIs, Modrinth/CurseForge Java APIs, TCP SLP ping | Native multiplayer transport, relay/invites, native mod registry |
| **Process Control** | Unified `GameRuntime` trait, PID tracking, stdout/stderr draining, launch timings | `javaw.exe` spawn, JVM GC presets, priority flags, early crash detector | Native binary spawn, local IPC control socket, crash capture |
| **Diagnostics** | Hardware specs, live CPU/RAM telemetry, rotating log sink | Game Doctor log signatures, Safe Mode (`.jar.safemode`), Java launch stage parser | In-frame CPU/GPU spans, frame-time histograms, capture viewer |
| **Mods & Content** | Security scanning framework, safe archive extraction | Fabric/Quilt/Forge/NeoForge JARs, `.mrpack`, resource/shader packs | Native content packages, sandboxed WASM mods, native shader specs |

## 3. Directory Layout Separation

```text
<HG_DATA_DIR>/
├── platform/                 # Shared settings, accounts DB, logs, crash dumps
├── java/                     # HG Java Runtime (compatible migration from existing layout)
│   ├── minecraft/
│   │   ├── versions/
│   │   ├── libraries/
│   │   └── assets/
│   ├── runtimes/             # Managed Temurin JREs (Java 8/17/21/25)
│   └── instances/            # Isolated modded/vanilla Java profiles
└── native/                   # HG Native Runtime (completely separate)
    ├── runtime/              # Versioned native engine executable + notices
    ├── prepared/             # User-local prepared resources (never bundled)
    ├── worlds/
    └── mods/
```

*Migration note:* Existing user data under current paths (`minecraft/`, `runtimes/`, `instances/`, `hg-launcher.db`) must remain readable in place without automatic deletion or destructive moves.

## 4. Proposed `GameRuntime` Contract (Conceptual)

Both runtimes implement a common async/event-driven lifecycle interface owned by `hg-runtime-manager`:

- `kind()` → `RuntimeKind::Java | RuntimeKind::Native`
- `inspect_prerequisites()` → checks Java/libraries/assets OR native executable/resources
- `prepare(progress_tx)` → downloads/verifies missing dependencies safely
- `launch(profile, auth_ctx, event_tx)` → spawns isolated OS process, returns `RuntimeHandle`
- `status(handle)` → running / booting / exited / crashed + elapsed timings
- `stop(handle)` → graceful shutdown request, with bounded fallback

## 5. Coexistence Guarantees

1. **Failure containment:** A crash in either runtime cannot crash `hg-shell` or corrupt the other runtime's data.
2. **Independent updates:** Updating HG Native Runtime never breaks installed Java loaders (Fabric/Forge/NeoForge/Quilt) or player worlds.
3. **Single-click continuity:** Existing Java profiles, accounts, skins, mods, and settings continue working identically.
4. **Licensing firewall:** Out-of-process execution prevents copyleft dependencies in a native runtime from tainting the launcher shell or Java tooling.

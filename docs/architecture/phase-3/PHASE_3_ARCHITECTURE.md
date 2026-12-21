# HG Platform — Phase 3 Architecture Proposal

> **Core Invariant:** Strictly preserves the Phase 1/2 **MIT Launcher** ↔ **Named Pipe IPC v1** ↔ **LGPL-3.0-or-later Native Runtime** boundary.

---

## 1. System Topology

```mermaid
flowchart TB
    subgraph MIT["MIT Layer — Desktop Shell & Platform Services"]
        UI["hg-launcher (egui/eframe)<br/>Profiles, Mods, Skins, Doctor, Telemetry UI"]
        DB["SQLite (rusqlite 0.44)<br/>Profiles, Servers, Settings"]
        RM["hg-runtime-manager<br/>Supervision & Health"]
        JRT["hg-runtime-java<br/>MC Java Edition Launch"]
        NC["hg-native-client<br/>IPC Client"]
        PLAT["hg-platform-core / hg-security<br/>hg-logging / hg-network / hg-hardware"]
        IPC["hg-ipc (Named Pipe v1)<br/>Token Auth + Timeouts + Confinement"]
    end

    subgraph LGPL["LGPL-3.0-or-later Layer — Native Runtime & Engine"]
        HOST["hg-native-bin (hg-native.exe)<br/>Process Host & IPC Command Router"]
        CORE["hg-core::Engine<br/>Lifecycle, Registry, Loop, Events,<br/>Workers, Resources, Memory, Diagnostics"]
        SUB_STORE["ChunkStoreSubsystem<br/>(wraps hg-chunk-store)"]
        SUB_SIMD["SimdComputeSubsystem<br/>(wraps hg-simd)"]
        PERF["hg-performance<br/>Registry, TimingRecorder, SlowRing"]
    end

    UI --> DB
    UI --> RM
    UI --> PLAT
    RM --> JRT
    RM --> NC
    NC --> IPC
    IPC --> HOST
    HOST --> CORE
    CORE --> SUB_STORE
    CORE --> SUB_SIMD
    CORE --> PERF
```

---

## 2. Major Subsystems & Responsibilities

| Subsystem / Layer | License | Responsibility |
|---|---|---|
| `hg-launcher` | `MIT` | User workflows, settings, accounts, SQLite persistence, Minecraft launching, diagnostics display |
| `hg-runtime-manager` | `MIT` | Starts/stops/monitors Java & Native runtimes, handles crash recovery & restart backoff |
| `hg-ipc` | `MIT` | Versioned, length-framed Named Pipe protocol with session token auth & path confinement |
| `hg-core::Engine` | `LGPL-3.0-or-later` | Lifecycle, topological subsystem orchestration, fixed-timestep loop, event bus, worker pool, resource store, logical memory budget, diagnostics |
| `ChunkStoreSubsystem` *(Phase 3.2)* | `LGPL-3.0-or-later` | Owns `SectorStore` as a managed `hg-core::Subsystem` with dependency order, clean shutdown `sync()`, and logical budget accounting |
| `SimdComputeSubsystem` *(Phase 3.2)* | `LGPL-3.0-or-later` | Exposes `hg-simd` capability report & worker-pooled batch unpack jobs for diagnostics/verification without blocking IPC |
| `hg-performance` | `LGPL-3.0-or-later` | Shared atomic counters/gauges, tail-mean timing summaries, bounded slow ring |

---

## 3. Communication & IPC Evolution (Backwards-Compatible)

- **Existing IPC v1 commands remain untouched** (`Hello`, `Initialize`, `GetRuntimeInfo`, `GetStatus`, `Heartbeat`, `Start`, `Stop`, `Shutdown`, `Error`).
- **`GetStatus` already carries `"engine": DiagnosticSnapshot`** (added in Phase 2.9). Phase 3.3 surfaces it directly inside `hg-launcher`'s Runtime panel — zero breaking IPC changes needed!
- **Optional additive IPC v1 extensions (Phase 3.2/3.4):** Only introduce new commands if needed (e.g., `RunSelfTest` / `AcknowledgeErrors`), preserving protocol version compatibility and strict `req.validate()` bounds.
- **No direct FFI or linking** between `MIT` crates and `LGPL` engine crates.

---

## 4. Startup, Execution & Shutdown Flow

1. **Launcher startup (`hg-launcher`):** Opens SQLite DB, loads `PlatformConfig::load_or_default`, initializes redacted rotating logs, discovers hardware, initializes `RuntimeManager`.
2. **Native runtime spawn (`hg-native-client`):** Generates CSPRNG session token, passes via `HG_NATIVE_SESSION_TOKEN` env var (cleared immediately by `hg-native.exe`), spawns `hg-native.exe --pipe \\.\pipe\hg-native-<uuid> --data-dir <confined>`.
3. **Engine initialization (`hg-native.exe`):** Builds `Engine` with `ChunkStoreSubsystem` → `SimdComputeSubsystem` (dependency order resolved via Kahn's algorithm). On `INITIALIZE`, confines path, initializes `Engine` (which runs `init()` in forward topological order and unwinds on failure).
4. **Active phase:** `START` transitions `Engine` to `Running`. IPC handler remains responsive and non-blocking; CPU/IO jobs offload onto `hg-core::WorkerPool` with bounded queues and `CancelToken`s.
5. **Pause / Resume (`STOP` / `START`):** `STOP` pauses engine cleanly and syncs `ChunkStoreSubsystem`.
6. **Graceful shutdown (`SHUTDOWN` or EOF/Drop):** `Engine::shutdown()` stops loop, shuts down subsystems in exact reverse order (`SimdComputeSubsystem` → `ChunkStoreSubsystem`, syncing durability), cancels/joins worker threads, invalidates session token, exits `0`.

---

## 5. Threading, Resource Ownership & Error Strategy

- **Main IPC Thread (`tokio` inside `hg-native-bin`):** Handles async Named Pipe framing, validation, auth, and lightweight state queries. Never performs heavy disk syncs or SIMD loops on the IPC loop once offloaded in Phase 3.2.
- **Engine Worker Pool (`hg-core::WorkerPool`):** Bounded `std::thread` pool sized with APU headroom (`reserved_threads: 2` or explicit `1..=2` for lightweight host mode). Parks cleanly on `Condvar::wait` (`0%` idle spin).
- **Ownership:** Single owner (`Engine`) inside `RuntimeServerState`; zero global mutable state; `SubsystemContext<'a>` passes explicit disjoint borrows (`events`, `workers`, `memory`, `diagnostics`).
- **Error Handling:** Typed `EngineError` / `IpcError` / `PlatformError` propagated cleanly across boundaries; `catch_unwind` isolates task panics and subsystem init/shutdown panics; no panics in `Drop`.

---

## 6. Configuration, Persistence & Security Boundaries

- **Configuration:** `PlatformConfig` (MIT, `platform-config.json`, atomic write with `.bak`) remains separate from `EngineConfig` (LGPL, passed by host). Schema versions checked explicitly on load.
- **Persistence:** Launcher state in SQLite (`rusqlite 0.44` with WAL/backups); native runtime opaque sector storage confined strictly under `<data_dir>/native/worlds/`.
- **Security:** Session token required for all IPC commands except token-establishing `INITIALIZE`; `validate_confined_dir` blocks path traversal/symlink escape; `hg_security::redact_secrets` scrubs logs; all queues/rings/histories strictly bounded.
- **Windows Integration:** Named Pipe ACLs (`hg-ipc::windows_pipe`), DPAPI token encryption (`hg-security`), Windows Job Object / process supervision (`hg-runtime-manager`), and future Authenticode-verified release update manifests (Phase 3.6).

# HG Platform — Phase 4 Architecture

## 1. High-Level System Architecture & Licensing Boundary

Phase 4 preserves the strict **MIT / LGPL-3.0-or-later** separation established in Phases 1–3. No MIT crate may depend on any LGPL crate (`hg-core`, `hg-performance`, `hg-simd`, `hg-chunk-store`, `hg-native-bin`).

```mermaid
flowchart TB
    subgraph MIT["MIT-Licensed Launcher & Platform Layer"]
        UI["apps/hg-launcher (eframe/egui 0.29)"]
        Core["hg-platform-core (paths, config, shared DTOs)"]
        Sec["hg-security (DPAPI, zip-safety, Ed25519 manifest)"]
        Net["hg-network (reqwest rustls, verified download)"]
        HW["hg-hardware (sysinfo, optional Windows PDH/DXGI)"]
        Log["hg-logging (redacted ring logs)"]
        Ipc["hg-ipc (Named Pipe DACL, v1 framing)"]
        Api["hg-runtime-api (GameRuntime trait)"]
        Mgr["hg-runtime-manager (RuntimeManager, recovery)"]
        Java["hg-runtime-java (JVM adapter)"]
        NClient["hg-native-client (IPC client, diagnostics DTO)"]
        DB[("SQLite WAL DB (with verified backup/rollback)")]
    end

    subgraph LGPL["LGPL-3.0-or-Later Native Engine Process"]
        NBin["hg-native-bin (hg-native.exe)"]
        HCore["hg-core (#![forbid(unsafe_code)])"]
        Perf["hg-performance"]
        Chunk["hg-chunk-store"]
        Simd["hg-simd"]
    end

    UI --> Core
    UI --> Sec
    UI --> Net
    UI --> HW
    UI --> Log
    UI --> Mgr
    UI --> Java
    UI --> NClient
    UI --> DB
    Mgr --> Api
    NClient --> Ipc
    NClient --> Api
    NClient -. "Authenticated Named Pipe (JSON v1)" .-> NBin
    NBin --> Ipc
    NBin --> HCore
    NBin --> Perf
    NBin --> Chunk
    NBin --> Simd
```

## 2. Component Responsibilities & Crate Ownership

| Responsibility | Owning Crate | License | Rationale |
|---|---|---|---|
| Shared paths, platform config, game-library/update DTOs | `crates/hg-platform-core` | MIT | Keeps domain types reusable outside GUI |
| Path confinement, archive extraction, DPAPI, signed manifest verification | `crates/hg-security` | MIT | Centralizes all fail-closed security logic |
| Bounded HTTPS client, manifest fetcher, resumable verified downloads | `crates/hg-network` | MIT | Reuses `reqwest` (`rustls-tls`) + `hg-security` |
| CPU/RAM/GPU static specs + live Windows telemetry sampling | `crates/hg-hardware` | MIT | Reuses `TelemetrySampler`; isolates optional Windows FFI |
| External process & runtime supervision, restart backoff | `crates/hg-runtime-manager` | MIT | Reuses `ExitClassification` / `RestartTracker` |
| SQLite persistence, migrations, mod profiles, backup index | `apps/hg-launcher/src/database/` | MIT | Keeps existing WAL backup/rollback pipeline intact |
| Game library scanning, launch orchestration, mod/world UX, update UI | `apps/hg-launcher` | MIT | Desktop orchestration & `egui` presentation |
| Engine lifecycle, subsystems, diagnostics, chunk/SIMD workloads | `engines/*` + `runtimes/hg-native-bin` | LGPL-3.0-or-later | Isolated out-of-process behind Named Pipe IPC |

## 3. Data Flow

```mermaid
sequenceDiagram
    participant UI as "egui UI Thread"
    participant State as "AppState (Bounded Event Channel)"
    participant BG as "Tokio / spawn_blocking Worker"
    participant Sec as "hg-security"
    participant DB as "SQLite WAL"

    UI->>BG: Trigger action (scan games / restore backup / check update)
    Note over UI: UI never blocks on disk or network I/O
    BG->>Sec: Validate paths, archives, URLs, or Ed25519 manifest
    Sec-->>BG: Ok(validated) or Err(fail-closed)
    BG->>DB: Persist metadata / backup record
    BG-->>State: Send bounded AppEvent
    State-->>UI: Update view state & status/error banner
```

## 4. Database Evolution Strategy (Additive Migrations Only)

All schema changes extend `apps/hg-launcher/src/database/migrations.rs` inside the existing `BEGIN IMMEDIATE` transaction with WAL online backup + `PRAGMA quick_check(1)` rollback (`CURRENT_DB_SCHEMA_VERSION` incremented from `3` to `4` when Phase 4.2 lands):

| New Table / Column | Phase | Purpose | Key Constraints |
|---|---|---|---|
| `games` table | 4.2 | Generic Windows game library (`id`, `title`, `source`, `install_dir`, `exe_path`, `launch_args`, `working_dir`, `icon_path`, `last_played_at`, `playtime_secs`, `status`, `created_at`, `updated_at`) | Unique `(exe_path)`; soft missing status instead of silent delete |
| `mod_profiles` & `mod_profile_entries` | 4.3 | Named enable/disable sets per Minecraft `installation_id` | `FOREIGN KEY(installation_id) REFERENCES installations(id) ON DELETE CASCADE` |
| `backups` (existing) | 4.3 | Reuse existing table (`kind`, `target_id`, `backup_path`, `size_bytes`, `created_at`, `notes`) for modpack, mod-profile, and world backup indexing | Verify file exists + zip integrity before restore |
| `update_history` (optional) | 4.7 | Record checked manifest versions, sequence numbers (anti-rollback baseline), and verification outcomes | Never store raw tokens or unsigned URLs as trusted |

Existing `accounts`, `installations`, `servers`, `benchmarks`, `five_stage_benchmarks`, `settings`, `modpacks`, `notifications`, `skins`, `skin_categories`, and `skin_search_history` remain backward compatible.

## 5. IPC Requirements
- **Existing v1 protocol (`crates/hg-ipc`) remains unchanged** for all Phase 4.1–4.7 milestones unless Phase 4.5 explicitly needs an additive diagnostic field.
- `GetStatus.engine` already delivers `NativeEngineDiagnosticsDto` (`runtimes/hg-native-client/src/diagnostics.rs`).
- If Phase 4.5 wants live engine tick/memory history, sample `fetch_engine_diagnostics` into a launcher-side bounded `VecDeque` rather than bloating the IPC wire payload.
- Optional **Phase 4.1 minor engine hygiene**: fix Phase 2.10 low finding `L-2` (or leave documented) and evaluate pre-sorting `diagnostics_snapshot` if polling rate ever increases beyond once per second.

## 6. UI Architecture (`eframe`/`egui` 0.29)
- Keep `eframe`/`egui` 0.29 — **no framework migration**.
- Add a unified `GameLibrary` navigation tab (or evolve `Installations` cleanly with a sub-view switcher so Minecraft users see zero disruption).
- Introduce reusable UI state helpers in `apps/hg-launcher/src/ui/components.rs`:
  - `loading_state_card(ui, label, pal)`
  - `error_banner(ui, message, retry_label, pal)`
  - `metric_badge(ui, kind: MetricKind, pal)` (`MEASURED` | `ESTIMATED` | `UNSUPPORTED`)
- Maintain strict non-blocking rule: all scanning, HTTP, hashing, zip extraction, and process launch steps run on Tokio or `spawn_blocking` with bounded concurrency (`Semaphore`) and report back via `AppState`'s bounded event channel.
- Extend `UiTour` (`HG_UI_TOUR_DIR`) whenever a new top-level tab is added.

## 7. Security Boundaries
1. **Path Confinement:** Custom game paths and backup restore targets pass through canonicalization / traversal checks (`hg_security::resolve_safe_relative_path`, `extract_zip_safely`). Never follow symlinks outside the target root during extraction or pruning.
2. **Untrusted Network & Manifests:** Update checking downloads at most `MAX_MANIFEST_ENVELOPE_BYTES` (`1 MiB`) over HTTPS only and validates through `hg_security::manifest::verify_signed_manifest` with `TrustedKeyRing` and anti-rollback `min_version`/`min_sequence`.
3. **No Silent Execution:** Update downloads stop at verified staging; launching an installer requires explicit user confirmation.
4. **Process Isolation:** Custom game launches never inherit `HG_NATIVE_SESSION_TOKEN` or launcher DPAPI secrets. Pass clean environment variables only.
5. **Least Privilege:** Zero automatic UAC elevation during game discovery, scanning, or telemetry sampling.

## 8. Windows Integration
- **Game Discovery (Opt-In, Read-Only):** Parse user-selected folders, Steam `libraryfolders.vdf` + `appmanifest_*.acf` (pure Rust text parser, no external tool), and Start Menu shortcuts safely without writing to external directories or registry.
- **Process Supervision:** Reuse `hg_native_client::ProcessJob` pattern (Windows Job Object optional per launch; note many launcher-style third-party games spawn child updaters so Job kill-on-close should be opt-in for external games).
- **Live GPU Telemetry:** Investigate Windows PDH (`\GPU Engine(*)\Utilization Percentage`) and DXGI (`IDXGIAdapter3::QueryVideoMemoryInfo`) behind `#[cfg(windows)]` inside `hg-hardware` with graceful degradation to `None` / `UNSUPPORTED`.
- **Packaging (Design First):** Produce reproducible portable zip + Authenticode-ready installer script blueprint (WiX or Inno Setup) before live distribution; avoid adding unsigned auto-updaters.

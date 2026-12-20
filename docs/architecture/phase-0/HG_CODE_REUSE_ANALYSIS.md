# HG Platform — Existing HG Launcher Code Reuse Analysis

> **Phase 0 Read-Only Analysis** | Classification: `REMAIN UNCHANGED` / `REUSE` / `MODIFY` / `REFACTOR` / `REPLACE` / `NEW`

Inspected codebase: `hg-launcher v1.1.0` (`58` Rust files, `16,469` lines under `src/`).

## Module-by-Module Classification

| Existing Path | Classification | Technical Reasoning |
|---|---|---|
| `src/security/mod.rs` | **REUSE** (minor hardening) | Production-ready SHA1/256/512 hashing, zip-slip protection, symlink rejection, path traversal guards, URL allowlisting, and Windows DPAPI encryption (only `6` `unsafe` lines in the entire repo). Minor follow-ups: compile redaction regexes once via `OnceLock`, strengthen non-Windows fallback and strict plaintext handling. |
| `src/network/mod.rs` | **REUSE** | Clean resumable HTTP Range downloader with retries and hash verification (`download_file_verified`). Consider making the IPv4-only socket binding configurable. |
| `src/app/configuration.rs` | **REUSE** | Atomic `.tmp` + rename writes, automatic `.bak` backups, undo support, and path safety checks (`ConfigManager`). Ready for platform-wide config use. |
| `src/core/cache.rs` | **REUSE** | Compact thread-safe `TtlCache<V>`. Suitable for launcher/metadata caching. |
| `src/core/hardware.rs` | **REUSE** (extend later) | Fast non-blocking Windows registry + `sysinfo` probe with async PowerShell CIM refinement. Add adapter-level GPU capability queries (`wgpu`) for native runtime defaults. |
| `src/core/memory.rs` | **REMAIN UNCHANGED** (move to `hg-runtime-java`) | JVM heap clamping, GC presets (`G1GC`, `Aikar`, `ZGC`, `Shenandoah`), and Java-version-aware flags. Essential for HG Java Runtime; unused by HG Native Runtime. |
| `src/utils/logging.rs` | **MODIFY** | `MemoryLogStore` and secret redaction are reusable, but `append_log_file()` opens/closes the file per line and `tracing` is barely wired. Replace file sink with buffered rotating `tracing-appender`. |
| `src/core/optimization.rs` | **MODIFY** | Keep `options.txt` preset backup/undo inside `hg-runtime-java`. In platform telemetry, persist a single `sysinfo::System` handle on a worker thread instead of calling `System::new_all()` + sleeping per poll. |
| `src/core/performance.rs` | **MODIFY** | Keep mod catalog inside `hg-runtime-java`. Update `run_native_benchmark()` so synthetic compute scores are clearly reported as compute scores rather than simulated FPS/frame-time samples. |
| `src/database/connection.rs`, `migrations.rs`, `models.rs` | **REFACTOR** | Solid WAL setup, schema versioning, backup/rollback, and `quick_check`. Currently wraps a single `Mutex<Connection>` and mixes platform tables (`accounts`, `settings`, `notifications`) with Java-specific tables (`installations`, `benchmarks`). Split schemas cleanly by boundary. |
| `src/minecraft/launcher.rs`, `java.rs`, `versions.rs`, `libraries.rs`, `assets.rs` | **MODIFY** (isolate into `hg-runtime-java`) | Working out-of-process Java launcher with mtime-cached launch metadata and `LaunchTimings`. Recommended fixes: enforce archive checksum verification for managed JRE downloads, propagate asset download failures instead of ignoring them, and remove hardcoded Windows classpath/rule assumptions for future portability. |
| `src/minecraft/world_profiles.rs` | **MODIFY** (Java metadata) / **REPLACE** (engine) | Adequate for launcher world cards and ZIP backups; convert blocking TCP Server List Ping to async. Replace entirely with HG World / Networking engines for native games. |
| `src/mod_manager/*` | **REMAIN UNCHANGED** (move to `hg-runtime-java`) | Solid Modrinth/CurseForge clients, `.mrpack` importer, loader compatibility scanner, and static JAR security scan. Remains scoped to Minecraft Java Edition. |
| `src/services/accounts.rs` | **MODIFY** | Reuse Mojang v3 offline UUID and Microsoft OAuth device-code chain. Introduce a platform-level identity trait so HG Platform accounts and Microsoft Java tokens remain cleanly decoupled. |
| `src/services/game_doctor.rs` | **REMAIN UNCHANGED** (move to `hg-runtime-java`) | Safe, non-destructive `.jar.safemode` toggling and log signature checks. |
| `src/skin_manager/*` | **REUSE** (`importer`, `offline_provider`, `preview::prepare_skin_rgba`) / **REPLACE** (engine 3D) | Skin normalization, legacy 64x32 mirroring, and byte-match offline sync fast-path work well. CPU-projected `egui::Mesh` preview is clean for launcher cards, but not a substitute for HG Graphics Engine. |
| `src/app/state.rs` | **REFACTOR** | `1,100`-line central state struct couples DB, HTTP, Tokio runtime, unbounded event channel, UI forms, and `egui` texture caches. Decompose into headless service handles + UI view models + bounded channels. |
| `src/app/application.rs` | **REFACTOR** | `1,092`-line shell file combining chrome, repaint throttling, dialogs, avatar loading, and automated UI tour. Keep visual layout and repaint throttling; delegate actions to `hg-runtime-manager`. |
| `src/ui/dashboard.rs` (`trigger_launch`, `trigger_install`, `parse_launch_progress_line`) | **REFACTOR** (extract) | Business logic and child process management must move out of the UI module into `hg-runtime-java`. |
| `src/ui/*` (remaining views) | **REUSE** | Keep the `egui 0.29` launcher interface, dark electric-blue identity, live launch progress pills, and responsive layout intact. |
| **Native Game Runtime & 12 Engines** | **NEW** | Create separately from the launcher executable to preserve stability and license hygiene. |

## Key Quality Strengths Observed

- Only **6 `unsafe` lines** across all `16,469` lines (all strictly isolated to OS DPAPI bindings).
- Only **4** `.unwrap()` / `.expect()` sites across `src/`.
- Verified crash hook, WAL SQLite backup/rollback, zip-slip defense, and out-of-process game isolation.

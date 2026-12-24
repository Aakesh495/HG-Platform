# HG Platform — Phase 6 Workflow Verification

## Verification Method Legend
- **Automated (fixture/tempdir):** Executed against isolated `tempfile::tempdir()` with zero access to `%APPDATA%\HG-Launcher`.
- **Mocked:** Executed against local `127.0.0.1` `TcpListener` HTTP server (no external network).
- **Manual (desktop kit ready):** Prepared outside repo in `...\scratch\hg-walkthrough\run-walkthrough.ps1` using disposable `HG_LAUNCHER_DATA_DIR`. Headless environment cannot click live `egui` windows.
- **Not exercised live:** Real Minecraft/Steam game launches and live external APIs (skipped to protect user saves/accounts).

## Workflow Matrix

| Workflow | Method | Result | Evidence / Notes |
|---|---|---|---|
| Launcher startup, navigation & clean shutdown | Automated (`smoke_launch`) + Manual kit | **PASS (automated)** / Manual pending | `HG_LAUNCHER_DATA_DIR` isolation verified across `app/state.rs:526` and `main.rs:24`; only 2 fallback `dirs::config_dir()` refs exist. |
| Steam discovery, registration, duplicate detection & relink conflict | Automated (`phase6_e2e_workflows`) | **PASS** | Measured `steam_discover=11.25ms` (debug fixture). Helper `unins000.exe` skipped; relinking onto existing game exe returns friendly conflict error. |
| Game profile create/edit/clone/apply/delete & restart persistence | Automated (`phase6_e2e_workflows`, `game_library`) | **PASS** | Reopened DB preserves 2 games, 1 game profile, launch args, and settings. |
| Mod JAR import, pre-switch dep preview & fail-safe backup switch | Automated (`phase6_e2e_workflows`, `profiles`, `dependencies`) | **PASS** | Corrupt JAR rejected; preview flags missing dep without mutating disk; `backup_and_switch=15.47ms` (debug fixture); backup failure aborts switch. |
| Modpack `.mrpack` export/import, backup restore & confined delete | Automated (`phase6_e2e_workflows`, `installer`, `hg-security`) | **PASS** | Export → import into second isolated instance → snapshot → restore succeeded; `../../do-not-delete.zip` canonical traversal rejected. |
| World backup ZIP, restore & interrupted staging recovery | Automated (`phase6_e2e_workflows`, `world_profiles`, `hg-security`) | **PASS** | Missing `LostWorld` restored from `.hg-prev`; existing `DemoWorld` preserved intact. `backup_world_zip` now runs off-thread in `ui/worlds.rs`. |
| Performance session real timestamps, edit, delete & restart persistence | Automated (`phase6_e2e_workflows`, `hg-hardware`) | **PASS** | Reopened DB preserves exact `started_at=10_000`, `ended_at=12_500`; unsupported sensors labeled `UNSUPPORTED`. |
| Update checks (Modrinth SHA-1 + signed manifest verifier) | Mocked + Automated | **PASS** | Mock HTTP `200`/`503` verified without modifying installed JARs; HTTP/userinfo/tampered/expired/unknown-key manifests fail closed. |
| SQLite older DB migrations (`v3/v5 -> v6`) & WAL rollback | Automated (`migrations`, `migration_suite`) | **PASS** | Existing rows preserved; FK cascades verified; corrupt DB rejected. |
| `hg-native` IPC v1 10k-heartbeat soak & durable mkdir | Automated (`--ignored` safe runs from P5 check) | **PASS** | Verified in P5 baseline (`3.20s`, `0.03s`). |

## Measured Timings (Host Debug Test Execution)
- `phase6_e2e_workflows` total: **0.16s** (`steam_discover=11.25ms`, `backup_and_switch=15.47ms`).
- `cargo build --workspace --release`: **2m 04s** (incremental on modified launcher crate).
- Prior `hg-core` release baselines remain valid (no `hg-core` source code changed in Phase 6).

## Distinctions Preserved
- `MemoryBudgetManager` tracks registered **logical** engine allocations only — not OS RSS (`sysinfo` reports OS RAM separately in Performance Center).
- `WorkerPool` `active` gauge mirror (P2.10 L-2) can transiently lag `stats().active_workers` (`AtomicUsize`), which does not affect task execution or completion counts.
- `diagnostics_snapshot` sorts timing records on demand (cold-path only; never called per UI frame).

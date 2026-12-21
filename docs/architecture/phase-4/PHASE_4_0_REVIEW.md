# HG Platform — Phase 4.0 Architecture & Planning Review

> **Status:** **`READY WITH LIMITATIONS`**  
> **Scope:** Planning & documentation only. Zero `.rs`, `Cargo.toml`, `Cargo.lock`, UI, DB, IPC, or CI files modified.

---

## 1. Repository Baseline
| Check | Verified Value |
|---|---|
| Current branch | `phase-2/hg-core-engine` (`main` does not exist locally or on `origin`) |
| Starting HEAD | `76cadaa422416bfc8ec6ed16b08e0def8aed3fd1` (Phase 3.8 final audit, CI `50800261817` 4/4 green) |
| Remote | `origin` → `https://github.com/Aakesh495/HG-Platform.git` |
| Unrelated untracked paths preserved | `HG_PROGRESS.md`, `PHASE_1_1_FINAL_VERIFICATION.md`, `docs/architecture/audits/`, `docs/architecture/phase-1-1/PHASE_1_1_FINAL_VERIFICATION.md` |
| Workspace size | 16 Rust crates (`apps/hg-launcher`, 8 `crates/*`, 3 `runtimes/*`, 4 `engines/*`) |
| Prior test baseline (Phase 3.8) | 170 passed, 0 failed, 10 ignored (38 suites) + 1 extended 10k IPC soak PASS (3.34s) |

## 2. Key Repository Audit Findings
1. **Minecraft & Mod Core Are Already Mature:** Much of what greenfield plans assume is missing already exists in `apps/hg-launcher/src/minecraft/*`, `mod_manager/*`, `skin_manager/*`, and `ui/*` (multi-loader versions, Temurin Java install, `.mrpack` import/export with zip-bomb caps, atomic backup snapshots, bounded multiplayer pings, JAR security scan, compatibility analysis).
2. **True Product Gaps Are Clear:**
   - No generic multi-game library (`games` table, custom Windows games, opt-in discovery).
   - No named mod profiles, mod update checker, or DB-indexed backup *restore* UI (even though SQLite `backups` table already exists!).
   - No world backup *restore* UI (only `backup_world_zip` exists).
   - No live CPU/RAM time-series graphs or live Windows GPU utilization metrics.
   - No live HTTPS update-fetch UI wired to `hg-security::manifest` (even though `auto_check_updates` and `last_update_check_at` already exist in `LauncherSettings`).
3. **Zero Major New Dependencies Required:** `eframe`/`egui 0.29`, `tokio`, `reqwest (rustls)`, `rusqlite`, `sysinfo`, `ring`, `zip`, `windows-sys`, `winreg`, `rfd`, `image` are already present.

## 3. Disposition of Phase 2.10 & Phase 3.8 Known Limitations

| Limitation | Source | Disposition | Target |
|---|---|---|---|
| Production release-signing key provisioning | Phase 3.8 #1 | Deferred until public distribution; Phase 4.7 implements dry-run verifier + packaging/key ceremony checklist | Phase 4.7 (docs) / Post-4.9 (keys) |
| Live HTTPS update-fetch UI wiring | Phase 3.8 #1 | **Address in Phase 4** (fail-closed, no auto-execute) | Phase 4.7 |
| `diagnostics_snapshot` on-demand sort (`664 µs` p50) | Phase 3.8 #2 | Keep deferred; enforce `>= 1s` polling rate in Phase 4.5 (do not poll per-frame) | Phase 4.5 (policy) / Later if needed |
| `MemoryBudgetManager` tracks logical allocations, not OS RSS | Phase 2.10 / 3.8 #3 | Remains deferred — keep clearly documented as logical engine memory; OS process memory is reported separately via `sysinfo` in `hg-hardware` | Deferred (label clearly) |
| Local GNU `winres compile failed: program not found` | Phase 2.10 L-7 / 3.8 #4 | Remains deferred — CI Windows MSVC builds cleanly | Deferred (non-blocking) |
| `WorkerPool` `active` gauge mirror transient lag | Phase 2.10 L-2 / 3.8 #5 | Optional minor fix in Phase 4.1 (`stats().active_workers` is already exact) | Phase 4.1 (optional) |
| Full CurseForge `.zip` export parity & file install | Phase 3.8 #6 | Deferred beyond Phase 4 MVP (requires user API key & separate scoping) | Post-Phase 4 |
| Incremental / differential backups | Phase 3.8 #6 | Deferred beyond Phase 4 MVP (bounded atomic zip snapshots suffice for now) | Post-Phase 4 |
| `accesskit` disabled on `eframe 0.29` (Linux CVE avoidance) | `Cargo.toml:29` | Document & mitigate via keyboard/contrast UX in Phase 4.6; isolate `eframe 0.30+` upgrade separately | Phase 4.6 / Separate task |

## 4. Key Architecture & Scope Decisions
- **Keep `eframe`/`egui 0.29`** — no UI framework migration.
- **Keep MIT / LGPL boundary strictly intact** — all Phase 4 product features live in MIT crates (`hg-platform-core`, `hg-security`, `hg-network`, `hg-hardware`, `hg-runtime-manager`, `hg-launcher`).
- **Do not rewrite working Minecraft launch code** — add restore, integrity repair, and profile orchestration cleanly around it.
- **Strict honesty for hardware metrics** — `MEASURED` / `ESTIMATED` / `UNSUPPORTED` badges everywhere; no fake FPS or temperatures.
- **Fail-closed updates** — zero silent auto-execution of downloaded binaries.
- **0 new external crates recommended** for Phases 4.1–4.4 and 4.6–4.7; optional `windows-sys` feature flags only for Phase 4.5 PDH/DXGI GPU metrics.

## 5. Recommended Milestone Sequence
1. **4.1** — Product Foundation & Shared Infrastructure
2. **4.2** — Game Library & Detection
3. **4.3** — Mod Management & Profiles
4. **4.4** — Minecraft Integration Polish
5. **4.5** — Performance Dashboard
6. **4.6** — Launcher UI Integration & UX Polish
7. **4.7** — Updates & Distribution (Dry-Run & Verification First)
8. **4.8** — Integration, Reliability & End-to-End Testing
9. **4.9** — Independent Phase 4 Final Audit

## 6. Open Questions Requiring User Input Before Certain Milestones
1. **Q1 (before Phase 4.2):** Should opt-in game discovery cover only **Steam + user-selected folders** for MVP, or also Epic/GOG/Xbox metadata parsing?
2. **Q2 (before Phase 4.2):** Should the new `Game Library` replace the `Installations` sidebar tab (with Minecraft & Other Games filters) or sit beside it as a separate tab?
3. **Q3 (before Phase 4.5):** Is adding narrowly scoped `unsafe` Windows PDH/DXGI FFI in `crates/hg-hardware` approved to expose live GPU utilization %, or should GPU % remain `UNSUPPORTED` until a pure-safe source is available?
4. **Q4 (before Phase 4.7):** Which update hosting endpoint / channel naming (`stable` / `beta`) will HG Platform eventually target (e.g., GitHub Releases HTTPS URL)?
5. **Q5 (branching):** Should Phase 4 implementation continue on `phase-2/hg-core-engine` or branch a new `phase-4/product-platform` branch from `76cadaa`?

## 7. Note on Minor Existing Documentation Issues
- No existing documentation files were modified during Phase 4.0 per strict scope rules.
- `apps/hg-launcher/src/ui/settings.rs:474` still says `"Version 1.1.0 • Crafted by HATTODI"` and `"Minecraft: Java Edition Launcher"` — update copy during Phase 4.6 once multi-game library ships.

## 8. Final Readiness Recommendation
**`READY WITH LIMITATIONS`**

The repository baseline is clean, well-tested, license-compliant, and CI-green (4/4). All seven Phase 4.0 planning documents are consistent with the actual codebase. Phase 4.1 can begin immediately once the user approves this plan (and confirms branching preference in Q5); Q1–Q4 can be confirmed ahead of their respective milestones.

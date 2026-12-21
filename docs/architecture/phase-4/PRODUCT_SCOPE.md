# HG Platform — Phase 4 Product Scope

Every product area below is grounded strictly in what exists in the repository at commit `76cadaa422416bfc8ec6ed16b08e0def8aed3fd1`.  
Legend: **Implemented** (production code exists) · **Partial** (core exists, gaps remain) · **Missing** (not yet in repo).

---

## Area A — Game Library & Detection

| Feature | Status | Priority | Complexity | Scope Tier | Notes / Evidence |
|---|---|---|---|---|---|
| Minecraft instance library | **Implemented** | P0 | Low | MVP | `installations` table + `ui/profiles.rs` manage MC instances |
| Multi-game library schema & CRUD | **Missing** | P0 | Medium | MVP | Need `games` table in SQLite (additive migration) |
| Custom Windows game registration (exe, args, working dir, icon) | **Missing** | P0 | Medium | MVP | Path-validated, never elevates silently |
| Opt-in Windows game discovery (Start Menu / Steam VDF / Xbox / common dirs) | **Missing** | P1 | High | MVP (basic) / Future (deep) | Must be read-only, opt-in, bounded scan, zero registry writes |
| Missing/broken installation detection & relink flow | **Missing** | P1 | Low | MVP | Verify executable exists & is inside permitted path |
| Local artwork/icon extraction & bounded cache | **Partial** | P2 | Low | Future | Launcher already caches skins/thumbnails; generalize safely |
| Unified launch integration + exit-code capture | **Partial** | P1 | Medium | MVP | `hg-runtime-manager` covers Java/Native; add generic external process launcher with Job Object option |

**User Value:** Unifies HG Platform into a genuine Windows game launcher rather than a Minecraft-only shell.  
**Dependencies:** Phase 4.1 shared DTO/DB migration helper; `hg-security` path validation.  
**Acceptance Criteria:** Users can add, validate, edit, launch, and remove custom Windows games without affecting Minecraft installations; opt-in scanner never hangs the UI or modifies external game folders.

---

## Area B — Mod Manager

| Feature | Status | Priority | Complexity | Scope Tier | Notes / Evidence |
|---|---|---|---|---|---|
| Modrinth search, details, versions, install | **Implemented** | P0 | Low | Existing | `mod_manager/modrinth.rs`, `ui/modrinth_store.rs` |
| Mod enable/disable, uninstall, JAR security scan | **Implemented** | P0 | Low | Existing | `mod_manager/installer.rs`, `ui/mods.rs` |
| Compatibility & dependency analysis | **Implemented** | P0 | Low | Existing | `mod_manager/compatibility.rs`, `dependencies.rs` |
| `.mrpack` import (zip-bomb caps) & atomic export | **Implemented** | P0 | Low | Existing | Hardened in Phase 3.5 |
| Atomic bounded backup snapshots | **Implemented** | P0 | Low | Existing | `create_backup_snapshot` (Phase 3.5) |
| Named mod profiles (switchable enable/disable sets) | **Missing** | P1 | Medium | MVP | Snapshot & apply mod active states with pre-switch safety check |
| DB-indexed backup history & one-click restore UI | **Partial** | P0 | Medium | MVP | `backups` SQLite table already exists (`migrations.rs:176`) |
| Mod update checker (Modrinth hash lookup) & rollback | **Missing** | P1 | Medium | MVP | Compare installed SHA-1/SHA-512 against Modrinth API |
| CurseForge file install (beyond search) | **Partial** | P2 | Medium | Future | `curseforge.rs` currently implements `search_curseforge` only (requires user API key) |
| CurseForge `.zip` manifest export parity | **Missing** | P2 | Medium | Future | Deferred from Phase 3.8 |
| Incremental / differential backups | **Missing** | P3 | High | Future | Deferred from Phase 3.8 |

**User Value:** Turns an already capable mod installer into a reversible, profile-driven mod management workflow.  
**Dependencies:** Existing `mod_manager/*`, `backups` table, Phase 4.1 bounded task helper.  
**Acceptance Criteria:** Switching profiles or updating mods creates a reversible backup record; restore verifies zip integrity and rejects traversal entries before modifying the instance folder.

---

## Area C — Minecraft Integration

| Feature | Status | Priority | Complexity | Scope Tier | Notes / Evidence |
|---|---|---|---|---|---|
| Mojang manifest + Fabric/Quilt/Forge/NeoForge versions | **Implemented** | P0 | Low | Existing | `minecraft/versions.rs` |
| Java runtime detection + Adoptium Temurin install | **Implemented** | P0 | Low | Existing | `minecraft/java.rs` |
| Assets, libraries, launch pipeline, LaunchTimings | **Implemented** | P0 | Low | Existing | `minecraft/{assets,libraries,launcher}.rs` |
| Worlds list, zip backup, bounded server pings | **Implemented** | P0 | Low | Existing | `minecraft/world_profiles.rs`, `ui/multiplayer.rs` (Phase 3.5) |
| Skin manager & offline preview | **Implemented** | P0 | Low | Existing | `skin_manager/*`, `ui/skins.rs` |
| World backup restore UI (safe extract + confirm) | **Missing** | P1 | Medium | MVP | Complements existing `backup_world_zip` |
| Instance integrity check & repair prompt | **Partial** | P1 | Low | MVP | `integrity_status` column exists; surface guided repair |
| Loader version upgrade assistant (backup-first) | **Missing** | P2 | Medium | Future | Detect mod incompatibilities before bumping loader |

**User Value:** Closes the backup-to-restore loop and protects player worlds without rewriting working launch code.  
**Dependencies:** Existing `minecraft/*`, `hg-security::extract_zip_safely`.  
**Acceptance Criteria:** Restoring a world backup validates archive limits/paths, extracts atomically to a staging directory, preserves the previous world folder until verified, and logs outcome.

---

## Area D — Performance Dashboard

| Feature | Status | Priority | Complexity | Scope Tier | Notes / Evidence |
|---|---|---|---|---|---|
| Live CPU % & RAM used/total/available (`sysinfo`) | **Implemented** | P0 | Low | Existing | `hg-hardware::TelemetrySampler` (reused handle, 10s process throttle) |
| Static GPU vendor/name/iGPU/VRAM detection | **Implemented** | P0 | Low | Existing | `hg-hardware::HardwareSpecs` |
| Heavy background process detection | **Implemented** | P0 | Low | Existing | `TelemetrySampler::sample(true)` |
| Live `hg-native` engine diagnostics card | **Implemented** | P0 | Low | Existing | Phase 3.3 (`ui/runtimes.rs`, `NativeEngineDiagnosticsDto`) |
| 5-stage native benchmark DB persistence | **Implemented** | P0 | Low | Existing | `benchmarks` & `five_stage_benchmarks` tables |
| Live time-series ring-buffer charts (CPU/RAM/engine ticks) | **Missing** | P1 | Low | MVP | Fixed-size `VecDeque` (e.g., 120 samples) rendered in `egui` |
| Live GPU utilization % & VRAM usage (Windows PDH/DXGI) | **Missing** | P1 | High | MVP (best-effort) | Must fall back cleanly to `"Unavailable on this GPU/driver"` |
| CPU/GPU temperature readout | **Missing** | P2 | High | Future | Standard unprivileged Windows APIs rarely expose temps; label `"Unsupported"` unless verified vendor/WMI source exists |
| Third-party game live FPS / frame-time capture | **Missing** | P3 | High | Future | Do NOT fake or inject unsigned DLLs; keep explicitly `"Not instrumented"` or evaluate opt-in external tool import |

**User Value:** Gives Windows gamers honest, glitch-free live graphs without misleading numbers or heavy polling.  
**Dependencies:** `hg-hardware`, `ui/performance.rs`, `ui/runtimes.rs`.  
**Acceptance Criteria:** Every metric carries an explicit badge (`MEASURED`, `ESTIMATED`, or `UNSUPPORTED`); UI thread never blocks on telemetry collection.

---

## Area E — Launcher UI & User Experience

| Feature | Status | Priority | Complexity | Scope Tier | Notes / Evidence |
|---|---|---|---|---|---|
| 13-tab `eframe`/`egui` 0.29 shell + 5 theme presets | **Implemented** | P0 | Low | Existing | `app/application.rs`, `ui/theme.rs` |
| Animated collapsible sidebar & `reduced_motion` | **Implemented** | P0 | Low | Existing | `LauncherSettings` |
| Automated screenshot tour (`HG_UI_TOUR_DIR`) | **Implemented** | P0 | Low | Existing | `app/application.rs::UiTour` |
| Unified Game Library nav view | **Missing** | P0 | Medium | MVP | Add alongside or unifying `Installations` |
| Consistent loading / empty / error banner components | **Partial** | P1 | Low | MVP | `empty_state_card` exists; standardize loading & retryable error cards |
| Keyboard navigation, shortcuts & contrast audit | **Missing** | P1 | Low | MVP | Document `accesskit` deferral (CVE note in root `Cargo.toml:29`) |
| Native `Update` status card in Settings/About | **Missing** | P1 | Low | MVP | Uses `LauncherSettings::auto_check_updates` & `last_update_check_at` |

**User Value:** Cohesive, responsive, keyboard-friendly desktop experience across every screen.  
**Dependencies:** Existing `ui/components.rs`, `ui/theme.rs`.  
**Acceptance Criteria:** Zero UI-thread blocking calls; all new views covered in `HG_UI_TOUR_DIR` and pass theme contrast check.

---

## Area F — Updates & Distribution

| Feature | Status | Priority | Complexity | Scope Tier | Notes / Evidence |
|---|---|---|---|---|---|
| Fail-closed Ed25519 signed manifest & SHA-256 verifier | **Implemented** | P0 | Low | Existing | `hg-security::manifest` (Phase 3.6, `ring`) |
| Resumable verified HTTPS downloads | **Implemented** | P0 | Low | Existing | `hg-network::download_file_verified` |
| `auto_check_updates` & `last_update_check_at` settings fields | **Implemented** | P0 | Low | Existing | `database/models.rs:208-210` |
| Live HTTPS manifest fetch + dry-run update checker service | **Missing** | P1 | Medium | MVP | Bounded size (`<= 1 MiB`), HTTPS-only, calls `verify_signed_manifest` |
| Update UI (channel, available version, release notes, verify status) | **Missing** | P1 | Low | MVP | Never executes downloaded binaries automatically |
| Staged update download + checksum check + user-triggered install plan | **Missing** | P1 | Medium | MVP (design + dry-run) | Full self-replace helper gated on production signing keys |
| Windows packaging pipeline (MSI/Inno/portable zip) & Authenticode signing | **Missing** | P2 | Medium | Future | Requires release certificate + offline signing key ceremony |

**User Value:** Enables trustworthy, tamper-resistant update awareness without risking supply-chain compromise.  
**Dependencies:** `hg-security::manifest`, `hg-network`, `LauncherSettings`.  
**Acceptance Criteria:** Tampered, expired, downgraded, unknown-key, or HTTP manifests fail closed with clear user-facing diagnostics; zero automatic execution of downloaded files.

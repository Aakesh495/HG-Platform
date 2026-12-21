# HG Platform — Phase 4 Milestone Roadmap

Every milestone is independently reviewable, testable, and gated by the standard CI matrix (`fmt`, `check`, `clippy -D warnings`, `test`, `release`, `MSRV 1.89.0`, `cargo-audit`, `cargo-deny`, and MIT/LGPL tree check).

```mermaid
flowchart LR
    P40["4.0 Planning"] --> P41["4.1 Foundation & Shared Infra"]
    P41 --> P42["4.2 Game Library & Detection"]
    P41 --> P43["4.3 Mod Manager & Profiles"]
    P43 --> P44["4.4 Minecraft Restore & Polish"]
    P41 --> P45["4.5 Performance Dashboard"]
    P42 --> P46["4.6 Launcher UI & UX Polish"]
    P44 --> P46
    P45 --> P46
    P41 --> P47["4.7 Updates & Distribution (Dry-Run)"]
    P46 --> P48["4.8 Integration & Reliability"]
    P47 --> P48
    P48 --> P49["4.9 Independent Final Audit"]
```

---

## Phase 4.0 — Architecture & Planning *(Current — Docs Only)*
- **Objective:** Audit repository baseline, map existing vs. missing features, define architecture, dependencies, risks, and roadmap.
- **Deliverables:** 7 planning documents under `docs/architecture/phase-4/`.
- **Out of Scope:** Any `.rs`, `Cargo.toml`, `Cargo.lock`, UI, DB, IPC, or CI changes.

---

## Phase 4.1 — Product Foundation & Shared Infrastructure
- **Objective:** Add small, reusable shared primitives and close low-cost UX/reliability foundations before feature milestones.
- **Scope:**
  - Add reusable `MetricKind` (`Measured`, `Estimated`, `Unsupported`) and shared game-library/update DTO types in `crates/hg-platform-core`.
  - Add reusable `loading_state_card`, `error_banner`, and `metric_badge` components in `apps/hg-launcher/src/ui/components.rs`.
  - Add helper for safe atomic directory swap / staging extraction in `crates/hg-security` (reused by Phases 4.3 and 4.4).
  - Optional: fix Phase 2.10 low finding `L-2` (`WorkerPool` `active` gauge mirror sync) in `engines/hg-core` if trivial.
- **Out of Scope:** DB migrations, game scanning, network update fetching, new UI tabs.
- **Prerequisites:** Phase 4.0 approved.
- **Crates / Files:** `crates/hg-platform-core`, `crates/hg-security`, `apps/hg-launcher/src/ui/components.rs`, optionally `engines/hg-core/src/worker_pool.rs`.
- **Tests:** DTO serialization roundtrips, staging-swap success/rollback/traversal rejection tests.
- **Security:** Reject symlinks and traversal in staging helper; preserve `#![forbid(unsafe_code)]` in `hg-core`.
- **Acceptance Criteria / DoD:** Shared primitives compile cleanly, pass all workspace tests & CI 4/4, MIT/LGPL boundary untouched.
- **Risks:** Over-abstracting helpers before consumers exist (keep strictly minimal).

---

## Phase 4.2 — Game Library & Detection
- **Objective:** Extend HG Platform from Minecraft-only installations into a unified Windows game library.
- **Scope:**
  - Additive SQLite schema v4 migration adding `games` table (with verified WAL backup/rollback).
  - CRUD operations for custom Windows games (title, executable, args, working dir, icon path, launch count/time).
  - Opt-in, read-only, bounded local discovery (pure-Rust Steam `libraryfolders.vdf` / `appmanifest_*.acf` parser + user-selected folder scan; no registry writes).
  - Missing/broken installation detection & relink action.
  - Generic external process launcher using clean environment variables (never leaks launcher secrets or `HG_NATIVE_SESSION_TOKEN`).
- **Out of Scope:** Game store purchases, DRM integration, third-party overlay injection, automatic background disk crawling without user consent.
- **Prerequisites:** Phase 4.1.
- **Crates / Files:** `crates/hg-platform-core`, `apps/hg-launcher/src/database/{migrations,models}.rs`, new `apps/hg-launcher/src/services/game_library.rs`, `apps/hg-launcher/src/ui/library.rs` (or unified view).
- **Tests:** Migration v3→v4 + rollback test, VDF parser tests (valid, malformed, oversized), path validation tests, missing-exe detection, clean-env launch verification.
- **Security:** Path canonicalization, no silent UAC elevation, no secret env inheritance, bounded scan depth & entry counts.
- **Acceptance Criteria / DoD:** Users can discover (opt-in), add, edit, validate, launch, and remove custom games; Minecraft installations remain untouched.
- **Risks:** R-4.03, R-4.04, R-4.07.

---

## Phase 4.3 — Mod Management & Profiles
- **Objective:** Upgrade mod workflows to be profile-driven, update-aware, and safely reversible.
- **Scope:**
  - Additive SQLite migration for `mod_profiles` and `mod_profile_entries` linked to `installations(id)`.
  - Create, clone, rename, switch, and delete named mod profiles (toggling `.jar` / `.jar.disabled` safely with pre-switch backup option).
  - DB-indexed backup history & one-click verified restore UI reusing the existing `backups` table and Phase 3.5 `create_backup_snapshot`.
  - Modrinth hash-based mod update checker (bounded concurrency, timeout, dry-run diff preview, user-confirmed apply with backup).
- **Out of Scope:** CurseForge full install/export parity and incremental differential backups (remain deferred).
- **Prerequisites:** Phase 4.1 (staging helper).
- **Crates / Files:** `apps/hg-launcher/src/database/migrations.rs`, `apps/hg-launcher/src/mod_manager/`, `apps/hg-launcher/src/ui/{mods,modpacks}.rs`.
- **Tests:** Profile create/switch/rollback roundtrip, backup index listing & verified restore (incl. zip-slip rejection), mock Modrinth update-diff logic.
- **Security:** Reject symlinks/traversal during restore; never overwrite unrelated files; bounded download & archive limits.
- **Acceptance Criteria / DoD:** Switching profiles and updating mods are atomic/reversible with visible backup entries in SQLite.
- **Risks:** R-4.02, R-4.03, R-4.12.

---

## Phase 4.4 — Minecraft Integration Polish
- **Objective:** Complete the safety loop for existing Minecraft installations without rewriting working launch code.
- **Scope:**
  - World backup *restore* UI (validate zip -> stage -> preserve prior world folder -> swap -> confirm).
  - Guided instance integrity re-check & missing library/asset repair prompt.
  - Clear backup-first guidance for switching loader versions (Fabric/Quilt/Forge/NeoForge).
- **Out of Scope:** Rewriting `minecraft/launcher.rs`, adding unofficial/piracy auth modes.
- **Prerequisites:** Phase 4.3 (shared backup history UI).
- **Crates / Files:** `apps/hg-launcher/src/minecraft/world_profiles.rs`, `apps/hg-launcher/src/ui/{worlds,profiles}.rs`.
- **Tests:** World restore roundtrip test, corrupt/traversal archive rejection preserving existing world untouched, integrity status update test.
- **Security:** Existing world folder is never deleted before the staged restore is verified complete.
- **Acceptance Criteria / DoD:** Full backup-and-restore workflow works end-to-end on isolated temp world directories.
- **Risks:** R-4.02, R-4.03.

---

## Phase 4.5 — Performance Dashboard
- **Objective:** Add honest live time-series charts and investigate best-effort Windows GPU utilization metrics.
- **Scope:**
  - Fixed-capacity ring buffers (`VecDeque`, e.g., 120 samples) for live CPU %, RAM used MB, and `hg-native` tick/memory stats (when running).
  - Lightweight `egui::Painter` sparkline/history charts in `ui/performance.rs` with zero new plotting crate.
  - Evaluate & optionally implement Windows PDH/DXGI live GPU utilization % and dedicated VRAM usage inside `crates/hg-hardware` with strict graceful fallback (`None` -> `UNSUPPORTED`).
  - Explicit `MEASURED` / `ESTIMATED` / `UNSUPPORTED` badges on every card (temperatures and third-party game FPS explicitly labeled `UNSUPPORTED` / `Not instrumented` unless verified source exists).
- **Out of Scope:** Kernel drivers, unsigned DLL FPS hooks, fabricated sensor estimates, adding `egui_plot`.
- **Prerequisites:** Phase 4.1 (`MetricKind` / `metric_badge`).
- **Crates / Files:** `crates/hg-hardware/src/lib.rs` (+ optional `windows_gpu.rs`), `apps/hg-launcher/src/app/state.rs`, `apps/hg-launcher/src/ui/performance.rs`.
- **Tests:** Ring-buffer capacity/wrapping tests, graceful fallback test when GPU counters unavailable, no-panic formatting of missing metrics.
- **Security / Safety:** Any Windows PDH/DXGI `unsafe` FFI strictly isolated in `hg-hardware` with `// SAFETY:` comments and zero privilege escalation.
- **Acceptance Criteria / DoD:** Dashboard stays responsive with bounded memory and accurately reports supported vs. unsupported hardware metrics on Windows.
- **Risks:** R-4.06, R-4.08, R-4.09.

---

## Phase 4.6 — Launcher UI Integration & UX Polish
- **Objective:** Unify navigation, state presentation, keyboard usability, and visual quality across all Phase 4 views.
- **Scope:**
  - Finalize top-level navigation integrating Game Library, Mod Profiles, World Restore, Performance Charts, and Settings/About cleanly.
  - Apply consistent `loading_state_card`, `error_banner`, and empty-state patterns across views.
  - Keyboard shortcuts & focus traversal pass, theme contrast verification across all 5 presets.
  - Update `HG_UI_TOUR_DIR` visual tour steps to capture new screens.
  - Document `accesskit` deferral (`eframe 0.29` CVE avoidance).
- **Out of Scope:** Migrating away from `eframe`/`egui`, upgrading `eframe` to 0.30+ (separate task).
- **Prerequisites:** Phases 4.2, 4.4, 4.5.
- **Crates / Files:** `apps/hg-launcher/src/app/application.rs`, `apps/hg-launcher/src/ui/*.rs`.
- **Tests:** UI tour smoke verification, theme contrast sanity check, full Clippy & unit tests.
- **Security:** Zero blocking I/O on UI thread; ensure error banners pass user-facing messages through secret redaction where needed.
- **Acceptance Criteria / DoD:** Cohesive layout across all tabs at standard desktop sizes, zero overlapping controls, zero un-redacted error leaks.
- **Risks:** R-4.10, R-4.11.

---

## Phase 4.7 — Updates & Distribution (Dry-Run & Verification First)
- **Objective:** Wire `hg-security::manifest` into an end-to-end, fail-closed HTTPS update checker and document Windows release packaging.
- **Scope:**
  - Add bounded HTTPS manifest fetcher (`<= 1 MiB`, HTTPS-only, timeout) in `crates/hg-network` invoking `hg_security::manifest::verify_signed_manifest`.
  - Wire `LauncherSettings::auto_check_updates`, `last_update_check_at`, channel selection, and manual **Check for Updates** button in `ui/settings.rs` (About/General).
  - Display clear verified status, release notes link (HTTPS only), and dry-run download verification flow — **never auto-execute downloaded binaries**.
  - Write Windows packaging blueprint (portable zip + installer script options + Authenticode/offline key ceremony checklist) under `docs/`.
- **Out of Scope:** Provisioning real production signing keys in repo, silent background self-replace execution.
- **Prerequisites:** Phase 4.1 (`hg-security::manifest` already complete from Phase 3.6).
- **Crates / Files:** `crates/hg-network`, `apps/hg-launcher/src/ui/settings.rs`, `apps/hg-launcher/src/app/state.rs`, `docs/architecture/phase-4/PACKAGING_BLUEPRINT.md`.
- **Tests:** Local mock HTTP/size-cap/non-HTTPS rejection tests, invalid-signature/expired/rollback UI error state tests, `last_update_check_at` persistence test.
- **Security:** Strict fail-closed policy; zero trusted keys embedded in repo until offline key ceremony; no insecure fallback.
- **Acceptance Criteria / DoD:** Update check verifies signed test manifests cleanly, rejects tampered/downgraded/HTTP responses, and never executes downloaded artifacts automatically.
- **Risks:** R-4.01.

---

## Phase 4.8 — Integration, Reliability & End-to-End Testing
- **Objective:** Validate all Phase 4 subsystems together under realistic Windows scenarios and stress conditions.
- **Scope:**
  - Cross-feature regression tests (migration v3→v4 with existing user data fixture, game library + Minecraft coexistence, mod profile switch + restore, world restore, update verifier fail-closed suite, telemetry fallback, `hg-native` IPC soak check).
  - Memory/handle stability check over sustained telemetry & library refresh cycles.
  - Review updated documentation accuracy (`README.md`, user-facing help text).
- **Out of Scope:** Adding new product features.
- **Prerequisites:** Phases 4.6, 4.7.
- **Tests:** Full `cargo test --workspace`, `--ignored` soak tests, `release` build, Windows smoke tour.
- **Acceptance Criteria / DoD:** Zero regressions across Phases 1–4, zero leaks or crashes under repeated workflows.
- **Risks:** Flaky timing tests in CI (mitigate with deterministic bounds).

---

## Phase 4.9 — Independent Phase 4 Final Audit
- **Objective:** Evidence-based independent audit matching Phase 2.10 and Phase 3.8 rigor (no new features).
- **Scope:** Full architecture, security, licensing, dependency, performance, reliability, and CI audit; produce `docs/architecture/phase-4/PHASE_4_9_FINAL_AUDIT.md` with explicit verdict (`READY`, `READY WITH LIMITATIONS`, or `NOT READY`).
- **Prerequisites:** Phase 4.8.
- **Acceptance Criteria / DoD:** All CI jobs green (4/4), MIT/LGPL boundary verified, zero unresolved Critical/High issues, commit history clean.

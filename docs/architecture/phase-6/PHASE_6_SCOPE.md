# HG Platform — Phase 6 Scope (Product Integration, Reliability & Release Readiness)

## Entry Gate Verification
- **Branch:** `phase-2/hg-core-engine` (tracks `origin/phase-2/hg-core-engine`; no `main` branch exists).
- **Phase 5 Baseline Commit:** `36ebf96a271b3e3f22459a8857b2bf22b97bc3a6` (`feat(phase-5): integrate profiles, Steam discovery, dep checks, mod updates, recovery, and closure fixes`).
- **Phase 5 CI Verification:** GitHub Actions run [`51544409595`](https://github.com/Aakesh495/HG-Platform/actions/runs/51544409595) — **4/4 green** (`Windows` 3m48s, `MSRV Rust 1.89.0` 1m01s, `cargo-audit` 11s, `cargo-deny` 18s).
- **Pre-existing unrelated untracked paths preserved intact:** `HG_PROGRESS.md`, `PHASE_1_1_FINAL_VERIFICATION.md`, `docs/architecture/audits/`, `docs/architecture/phase-1-1/PHASE_1_1_FINAL_VERIFICATION.md`.

## Unified Phase 6 Objectives (No Sub-Phases)
1. Consistent, safe, non-blocking launcher UX across existing game, mod, Minecraft, backup, and performance workflows.
2. Duplicate-submission guards, stale-result protection on profile/installation switches, and background execution for expensive disk operations.
3. Repeatable automated end-to-end verification using disposable `tempfile::tempdir()` fixtures (plus disposable `HG_LAUNCHER_DATA_DIR` manual walkthrough kit).
4. Release readiness documentation separating local, automated, mocked, manual, and CI evidence.

## Explicitly Out of Scope (Deferred — Users Cannot Do Today)
| Deferred Item | What Users Cannot Do Today | Approval Status |
|---|---|---|
| Live GPU %, temperatures & 3rd-party game FPS | Cannot see live GPU utilization %, CPU/GPU temps, or injected FPS overlays (honestly labeled `UNSUPPORTED`). | Approved deferral (P4.9 → P5 → P6) |
| `accesskit` / `eframe` 0.30+ upgrade | OS screen-reader accessibility tree is disabled on `eframe 0.29` (avoids Linux `quick-xml` 0.30.0 CVE). | Approved deferral (P4.9 → P5 → P6) |
| CurseForge file install & `.zip` export parity | Can search CurseForge with a user API key, but cannot directly install CurseForge files or export CurseForge `.zip` packs. | Approved deferral (P4.9 → P5 → P6) |
| Differential / incremental backups | Backups are full atomic ZIP snapshots only. | Approved deferral (P4.9 → P5 → P6) |
| Production Ed25519 keys, Authenticode & live feed | Cannot receive live signed self-updates; fail-closed verifier rejects feeds with empty `TrustedKeyRing`. | External setup & security review required |
| Plugin marketplaces, cloud accounts, cloud sync | Local-only profiles/settings; no cloud sync or third-party plugin marketplace. | Out of scope |

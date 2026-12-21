# HG Platform — Phase 3 Risk Register

| ID | Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|---|
| **R-1** | **MIT / LGPL license boundary accidentally broken** when Launcher UI displays `DiagnosticSnapshot` or uses engine types | Medium | Critical | Use pure JSON DTOs on the MIT side (`hg-native-client` / `hg-launcher`) over `hg-ipc` v1; enforce `cargo tree -p hg-launcher -e normal` check on every milestone |
| **R-2** | **Scope creep into AAA rendering/ECS** before native runtime & product fundamentals mature | High | High | Keep Phase 3 strictly bounded to Milestones 3.1–3.8; defer rendering/physics/audio/multiplayer game protocols to Phase 4+ |
| **R-3** | **Borrow-checker / lock-ordering regressions** when extending `SubsystemContext<'a>` with `events`, `workers`, `memory`, `diagnostics` (M-3) | Medium | Medium | Borrow disjoint `Engine` fields directly (no wrapping `Engine` in a giant `Mutex`); keep `EventBus` lock hierarchy strictly `channels -> channel.inner -> entry.queue`; record timings outside subsystem mutable borrow |
| **R-4** | **Silent telemetry loss on long sessions** if `TimingRecorder` hits `MAX_TIMINGS` (1,000,000) | High | Medium | Implement automatic rolling window rotation in Phase 3.1 (M-2) using Phase 2.8's `TimingRecorder::reset()` |
| **R-5** | **Unverified third-party downloads or update tampering** in `.mrpack` / future self-updater | Medium | Critical | Require HTTPS-only URLs, SHA-256/SHA-512 verification, zip-slip/symlink rejection, and fail-closed verification in Phase 3.6; no silent auto-execution |
| **R-6** | **Resource exhaustion on low-RAM / APU laptops** (e.g., detached threads in `ui/multiplayer.rs`, oversized IPC frames) | Medium | Medium | Bound all ping tasks, keep `hg-native` worker pool at `1..=2` threads by default, keep all queues/rings bounded |
| **R-7** | **MSRV 1.89.0 drift** because local toolchain (`1.100.1`) is newer than declared MSRV | Medium | Medium | Avoid post-1.89 std APIs and Rust 2024 syntax in `edition = "2021"` crates; treat CI `MSRV (Rust 1.89.0)` job as authoritative gate |
| **R-8** | **Benchmark distortion** on thermal-throttled/battery-powered laptops | Medium | Low | Run Phase 3.4 baselines plugged in, warm up first, report variance and environment metadata alongside raw numbers |
| **R-9** | **Documentation drift** (root `README.md` currently describes legacy Electron launcher) | High | Low | Update root `README.md` explicitly in Phase 3.5 to reflect the active Rust workspace |

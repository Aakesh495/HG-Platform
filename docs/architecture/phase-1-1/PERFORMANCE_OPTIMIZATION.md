# HG Platform — Performance & Threading Optimizations (Phase 1.1)

## 1. Bounded Event Channel (`apps/hg-launcher/src/app/state.rs`)

- Replaced `tokio::sync::mpsc::unbounded_channel()` with `BoundedEventSender` wrapping `tokio::sync::mpsc::channel(512)`.
- Non-blocking `try_send()` guarantees workers and shutdown paths cannot deadlock if the UI stops draining.
- Tracks `dropped_count()` and `saturation_events()` atomically and emits `tracing::warn!` on saturation (no silent hiding).
- Unit-tested in `state::tests::bounded_event_channel_tracks_saturation_and_never_deadlocks`.

## 2. Persistent Telemetry Worker (`apps/hg-launcher/src/app/state.rs`)

- Replaced per-2.5s `std::thread::spawn` with a single named background thread (`hg-telemetry`) synchronized via `Mutex<(bool, bool)>` + `Condvar`.
- Zero idle CPU usage while waiting on `Condvar::wait`.
- `impl Drop for AppState` signals shutdown and cleanly joins the thread on exit.

## 3. Throttled Process Polling (`crates/hg-hardware/src/lib.rs`)

- `TelemetrySampler::sample(true)` now caches `heavy_processes` and refreshes `ProcessesToUpdate::All` at most once every **10 seconds** (`PROCESS_REFRESH_INTERVAL`), while still refreshing CPU % and RAM usage every poll.
- Unit-tested in `hg_hardware::tests::telemetry_sampler_reuses_cached_process_snapshot`.

## 4. Benchmark Conditions & Measurements

See `PHASE_1_1_COMPLETION_REPORT.md` for exact executed test/measurement outputs on the target Ryzen 7 5825U / 16 GB DDR4 / Radeon Vega 8 / Windows 11 NVMe SSD system. Unexecuted long-duration soak benchmarks are explicitly marked as not executed.

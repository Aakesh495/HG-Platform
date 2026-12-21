# Phase 4.5 Implementation Report — Performance Dashboard

## Objective
Add bounded live CPU/RAM time-series sparkline charts using `egui::Painter` and enforce honest sensor availability badges (`MEASURED` / `UNSUPPORTED`) with zero new dependencies and zero new `unsafe` code.

## Changes Made
- **`crates/hg-hardware/src/lib.rs`:** Added fixed-capacity `TelemetryHistory` ring buffer (`DEFAULT_TELEMETRY_HISTORY_CAPACITY = 120`, clamps CPU/RAM percentages to `[0.0, 100.0]`, guards against zero total RAM division).
- **`apps/hg-launcher/src/app/state.rs`:** Added `telemetry_history` field on `AppState` and pushed every incoming `AppEvent::SystemTelemetrySample`.
- **`apps/hg-launcher/src/ui/performance.rs`:** Added `render_telemetry_history_card` and `paint_sparkline` (pure `egui::Painter`, zero plotting crate) showing CPU % and RAM % history alongside explicit `MEASURED` / `UNSUPPORTED` badges (live GPU %, temperatures, and third-party game FPS are honestly labeled `UNSUPPORTED`).

## Tests Added
- `hg_hardware::tests::telemetry_history_enforces_capacity_and_clamps_percentages`

## Verification
- `cargo fmt --all -- --check`: PASS
- `cargo clippy -p hg-hardware -p hg-launcher --all-targets -- -D warnings`: PASS
- `cargo test -p hg-hardware`: 3 passed, 0 failed
- `cargo test -p hg-launcher --lib`: 15 passed, 0 failed
- Zero new external crates, zero new `unsafe` blocks.

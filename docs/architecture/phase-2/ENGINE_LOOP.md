# Phase 2.0 — Fixed Timestep Engine Loop Design (`hg_core::engine_loop`)

## 1. Purpose

Provides a deterministic, allocation-free fixed-timestep simulation clock with frame-delta clamping, bounded catch-up protection against the "spiral of death", interpolation alpha for decoupled visual updates, pause/resume support, and rolling frame statistics.

## 2. Configuration

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopConfig {
    /// Fixed simulation frequency in Hz (default: 60 Hz; valid: 1..=1000).
    pub fixed_tick_hz: u32,
    /// Maximum incoming wall-clock delta accepted per frame (default: 250 ms).
    pub max_frame_dt_ms: u32,
    /// Maximum fixed simulation ticks executed per single frame (default: 5).
    pub max_steps_per_frame: u32,
    /// Optional target frame cap for idle pacing hints (None = uncapped).
    pub target_frame_hz: Option<u32>,
}
```

Validated strictly during `EngineConfig::validate()`:
- `fixed_tick_hz`: `1..=1000`
- `max_frame_dt_ms`: `1..=2000`
- `max_steps_per_frame`: `1..=32`
- `target_frame_hz`: if `Some(hz)`, `1..=1000`

## 3. Accumulator & Spiral-of-Death Protection

```text
frame_dt_raw = wall_dt
frame_dt     = min(frame_dt_raw, max_frame_dt)   // Clamp OS sleep / debugger pause spikes
if paused {
    // Do NOT accumulate sim time; keep tick_index & accumulator frozen.
    return FrameStepReport { steps: 0, alpha: last_alpha, clamped: false, dropped_dt: Duration::ZERO };
}
accumulator += frame_dt
steps = 0
while accumulator >= fixed_dt && steps < max_steps_per_frame {
    accumulator -= fixed_dt
    tick_index  += 1
    steps       += 1
}
dropped = if accumulator >= fixed_dt {
    // Drop excess backlog instead of entering an unbounded catch-up loop.
    let excess = accumulator - (accumulator % fixed_dt);
    accumulator %= fixed_dt;
    excess
} else {
    Duration::ZERO
};
alpha = accumulator.as_secs_f64() / fixed_dt.as_secs_f64()   // Strictly in [0.0, 1.0)
```

### Key Guarantees
1. **Deterministic `fixed_dt`:** Every `fixed_update(dt)` receives exact integer-nanosecond `Duration::from_nanos(1_000_000_000 / u64::from(fixed_tick_hz))` to avoid floating-point drift.
2. **Bounded catch-up:** At most `max_steps_per_frame` simulation steps execute per frame; excess ticks are explicitly tracked in `FrameStats::total_dropped_ticks` and incremented on an `hg_performance::Counter` — never hidden silently.
3. **Interpolation:** `alpha` is guaranteed in `[0.0, 1.0)` (clamped against floating-point edge rounding to `1.0 - f64::EPSILON`) for future renderers/HUDs to interpolate between previous and current simulation states.
4. **Pause / Resume:** Pausing freezes `accumulator` and `tick_index` without accumulating a stall burst on resume; the clock marks `reset_wall_clock = true` on `resume()` so the first post-resume frame starts cleanly.
5. **Zero hot-loop allocations:** `FixedTimestepClock` contains only scalar fields (`Duration`, `u64`, `u32`, `f64`, `bool`).

## 4. Frame Statistics & Pacing Hint

```rust
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameStats {
    pub frame_index: u64,
    pub tick_index: u64,
    pub last_frame_dt_ms: f64,
    pub last_steps_executed: u32,
    pub last_alpha: f64,
    pub total_clamped_frames: u64,
    pub total_dropped_ticks: u64,
    pub paused: bool,
}
```

When `target_frame_hz` is configured, `EngineLoop::recommended_sleep(frame_elapsed)` returns `Option<Duration>` so the host can park without busy-waiting, keeping idle CPU usage minimal.

## 5. Headless Execution Compatibility

`Engine::step_frame(wall_dt)` accepts an explicit `wall_dt: Duration` (plus an optional `run_with_wall_clock()` helper), making unit tests 100% deterministic with zero `std::thread::sleep` flakiness.

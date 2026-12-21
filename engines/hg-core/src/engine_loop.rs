//! Deterministic fixed-timestep engine loop and pacing hints.
//!
//! Implements the design in `docs/architecture/phase-2/ENGINE_LOOP.md`:
//! - Zero hot-loop heap allocations (scalar state only).
//! - Exact integer-nanosecond `fixed_dt` to avoid floating-point accumulation drift.
//! - Wall-clock delta clamping and bounded catch-up steps (spiral-of-death protection).
//! - Interpolation `alpha` strictly within `[0.0, 1.0)`.
//! - Pause/resume support freezing simulation time with zero post-resume catch-up burst.
//! - Optional `target_frame_hz` sleep hints to avoid busy-waiting.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::{ConfigError, EngineResult};

/// Default fixed simulation frequency in Hz.
pub const DEFAULT_FIXED_TICK_HZ: u32 = 60;
/// Minimum allowed fixed simulation frequency in Hz.
pub const MIN_FIXED_TICK_HZ: u32 = 1;
/// Maximum allowed fixed simulation frequency in Hz.
pub const MAX_FIXED_TICK_HZ: u32 = 1000;

/// Default maximum accepted incoming wall-clock frame delta in milliseconds.
pub const DEFAULT_MAX_FRAME_DT_MS: u32 = 250;
/// Minimum allowed maximum frame delta in milliseconds.
pub const MIN_MAX_FRAME_DT_MS: u32 = 1;
/// Maximum allowed maximum frame delta in milliseconds.
pub const MAX_MAX_FRAME_DT_MS: u32 = 2000;

/// Default maximum fixed simulation ticks executed per single frame.
pub const DEFAULT_MAX_STEPS_PER_FRAME: u32 = 5;
/// Minimum allowed simulation ticks per frame.
pub const MIN_MAX_STEPS_PER_FRAME: u32 = 1;
/// Maximum allowed simulation ticks per frame.
pub const MAX_MAX_STEPS_PER_FRAME: u32 = 32;

/// Minimum allowed optional target frame cap in Hz.
pub const MIN_TARGET_FRAME_HZ: u32 = 1;
/// Maximum allowed optional target frame cap in Hz.
pub const MAX_TARGET_FRAME_HZ: u32 = 1000;

/// Configuration for the fixed-timestep [`EngineLoop`] and [`FixedTimestepClock`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopConfig {
    /// Fixed simulation frequency in Hz (default: `60`; valid: `1..=1000`).
    pub fixed_tick_hz: u32,
    /// Maximum incoming wall-clock delta accepted per frame in ms (default: `250`; valid: `1..=2000`).
    pub max_frame_dt_ms: u32,
    /// Maximum fixed simulation ticks executed per single frame (default: `5`; valid: `1..=32`).
    pub max_steps_per_frame: u32,
    /// Optional target frame cap for idle pacing hints (`None` = uncapped; valid: `1..=1000`).
    pub target_frame_hz: Option<u32>,
}

impl Default for LoopConfig {
    fn default() -> Self {
        Self {
            fixed_tick_hz: DEFAULT_FIXED_TICK_HZ,
            max_frame_dt_ms: DEFAULT_MAX_FRAME_DT_MS,
            max_steps_per_frame: DEFAULT_MAX_STEPS_PER_FRAME,
            target_frame_hz: None,
        }
    }
}

impl LoopConfig {
    /// Validates all loop configuration bounds.
    pub fn validate(&self) -> Result<(), ConfigError> {
        if !(MIN_FIXED_TICK_HZ..=MAX_FIXED_TICK_HZ).contains(&self.fixed_tick_hz) {
            return Err(ConfigError::InvalidFixedTickHz {
                value: self.fixed_tick_hz,
                min: MIN_FIXED_TICK_HZ,
                max: MAX_FIXED_TICK_HZ,
            });
        }
        if !(MIN_MAX_FRAME_DT_MS..=MAX_MAX_FRAME_DT_MS).contains(&self.max_frame_dt_ms) {
            return Err(ConfigError::InvalidMaxFrameDtMs {
                value: self.max_frame_dt_ms,
                min: MIN_MAX_FRAME_DT_MS,
                max: MAX_MAX_FRAME_DT_MS,
            });
        }
        if !(MIN_MAX_STEPS_PER_FRAME..=MAX_MAX_STEPS_PER_FRAME).contains(&self.max_steps_per_frame)
        {
            return Err(ConfigError::InvalidMaxStepsPerFrame {
                value: self.max_steps_per_frame,
                min: MIN_MAX_STEPS_PER_FRAME,
                max: MAX_MAX_STEPS_PER_FRAME,
            });
        }
        if let Some(hz) = self.target_frame_hz {
            if !(MIN_TARGET_FRAME_HZ..=MAX_TARGET_FRAME_HZ).contains(&hz) {
                return Err(ConfigError::InvalidTargetFrameHz {
                    value: hz,
                    min: MIN_TARGET_FRAME_HZ,
                    max: MAX_TARGET_FRAME_HZ,
                });
            }
        }
        Ok(())
    }

    /// Returns the exact integer-nanosecond duration of one fixed simulation tick.
    ///
    /// Caller should validate `self` first; values of `0` fall back safely to `DEFAULT_FIXED_TICK_HZ`.
    pub fn fixed_dt(&self) -> Duration {
        let hz = if self.fixed_tick_hz == 0 {
            DEFAULT_FIXED_TICK_HZ
        } else {
            self.fixed_tick_hz
        };
        Duration::from_nanos(1_000_000_000 / u64::from(hz))
    }

    /// Returns the target frame duration when `target_frame_hz` is configured.
    pub fn target_frame_dt(&self) -> Option<Duration> {
        self.target_frame_hz
            .filter(|&hz| hz > 0)
            .map(|hz| Duration::from_nanos(1_000_000_000 / u64::from(hz)))
    }
}

/// Output produced by advancing [`FixedTimestepClock`] or [`EngineLoop`] for one frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameStepReport {
    /// Monotonic frame index (not incremented while paused).
    pub frame_index: u64,
    /// Number of fixed simulation ticks to execute for this frame.
    pub steps: u32,
    /// Duration of each fixed simulation tick.
    pub fixed_dt: Duration,
    /// Whether the incoming `wall_dt` was clamped to `max_frame_dt_ms`.
    pub clamped: bool,
    /// Whole simulation ticks dropped to prevent spiral-of-death catch-up.
    pub dropped_ticks: u64,
    /// Total dropped backlog duration corresponding to `dropped_ticks`.
    pub dropped_dt: Duration,
    /// Interpolation factor strictly within `[0.0, 1.0)`.
    pub alpha: f64,
    /// Whether simulation time is currently paused.
    pub paused: bool,
}

/// Rolling cumulative frame and simulation statistics exposed to diagnostics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameStats {
    /// Total frames stepped while unpaused.
    pub frame_index: u64,
    /// Total fixed simulation ticks executed.
    pub tick_index: u64,
    /// Most recent (post-clamp) frame delta in milliseconds.
    pub last_frame_dt_ms: f64,
    /// Number of fixed ticks executed on the most recent frame.
    pub last_steps_executed: u32,
    /// Most recent interpolation alpha in `[0.0, 1.0)`.
    pub last_alpha: f64,
    /// Total frames where `wall_dt` exceeded `max_frame_dt_ms`.
    pub total_clamped_frames: u64,
    /// Total ticks dropped due to `max_steps_per_frame` backlog clamping.
    pub total_dropped_ticks: u64,
    /// Whether the clock is currently paused.
    pub paused: bool,
}

/// Allocation-free fixed-timestep accumulator with spiral-of-death protection.
#[derive(Debug, Clone)]
pub struct FixedTimestepClock {
    fixed_dt: Duration,
    fixed_dt_nanos: u128,
    max_frame_dt: Duration,
    max_steps_per_frame: u32,
    accumulator: Duration,
    frame_index: u64,
    tick_index: u64,
    last_frame_dt_ms: f64,
    last_steps_executed: u32,
    last_alpha: f64,
    total_clamped_frames: u64,
    total_dropped_ticks: u64,
    paused: bool,
    reset_wall_clock: bool,
}

impl FixedTimestepClock {
    /// Creates a new validated fixed-timestep clock.
    pub fn new(config: &LoopConfig) -> EngineResult<Self> {
        config.validate()?;
        let fixed_dt = config.fixed_dt();
        Ok(Self {
            fixed_dt,
            fixed_dt_nanos: fixed_dt.as_nanos().max(1),
            max_frame_dt: Duration::from_millis(u64::from(config.max_frame_dt_ms)),
            max_steps_per_frame: config.max_steps_per_frame,
            accumulator: Duration::ZERO,
            frame_index: 0,
            tick_index: 0,
            last_frame_dt_ms: 0.0,
            last_steps_executed: 0,
            last_alpha: 0.0,
            total_clamped_frames: 0,
            total_dropped_ticks: 0,
            paused: false,
            reset_wall_clock: true,
        })
    }

    /// Returns the exact fixed simulation tick duration.
    pub fn fixed_dt(&self) -> Duration {
        self.fixed_dt
    }

    /// Returns the current unconsumed remainder inside the accumulator.
    pub fn accumulator(&self) -> Duration {
        self.accumulator
    }

    /// Returns `true` when simulation accumulation is paused.
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Pauses simulation accumulation without discarding the buffered remainder.
    pub fn pause(&mut self) {
        self.paused = true;
    }

    /// Resumes simulation accumulation and signals the wall-clock driver to reset its baseline.
    pub fn resume(&mut self) {
        if self.paused {
            self.paused = false;
            self.reset_wall_clock = true;
        }
    }

    /// Returns and clears the pending wall-clock reset flag.
    pub fn take_reset_wall_clock(&mut self) -> bool {
        let flag = self.reset_wall_clock;
        self.reset_wall_clock = false;
        flag
    }

    /// Resets accumulator and counters back to zero while preserving configuration.
    pub fn reset(&mut self) {
        self.accumulator = Duration::ZERO;
        self.frame_index = 0;
        self.tick_index = 0;
        self.last_frame_dt_ms = 0.0;
        self.last_steps_executed = 0;
        self.last_alpha = 0.0;
        self.total_clamped_frames = 0;
        self.total_dropped_ticks = 0;
        self.reset_wall_clock = true;
    }

    /// Advances the clock by `wall_dt` without allocating or reading the OS clock.
    pub fn step(&mut self, wall_dt: Duration) -> FrameStepReport {
        if self.paused {
            return FrameStepReport {
                frame_index: self.frame_index,
                steps: 0,
                fixed_dt: self.fixed_dt,
                clamped: false,
                dropped_ticks: 0,
                dropped_dt: Duration::ZERO,
                alpha: self.last_alpha,
                paused: true,
            };
        }

        let clamped = wall_dt > self.max_frame_dt;
        let frame_dt = if clamped { self.max_frame_dt } else { wall_dt };
        if clamped {
            self.total_clamped_frames = self.total_clamped_frames.saturating_add(1);
        }

        self.frame_index = self.frame_index.saturating_add(1);
        self.last_frame_dt_ms = frame_dt.as_secs_f64() * 1000.0;
        self.accumulator = self.accumulator.saturating_add(frame_dt);

        let mut steps = 0u32;
        while self.accumulator >= self.fixed_dt && steps < self.max_steps_per_frame {
            self.accumulator -= self.fixed_dt;
            self.tick_index = self.tick_index.saturating_add(1);
            steps += 1;
        }

        let (dropped_ticks, dropped_dt) = if self.accumulator >= self.fixed_dt {
            let acc_nanos = self.accumulator.as_nanos();
            let ticks = u64::try_from(acc_nanos / self.fixed_dt_nanos).unwrap_or(u64::MAX);
            let rem_nanos = acc_nanos % self.fixed_dt_nanos;
            let dropped_nanos = acc_nanos - rem_nanos;
            self.accumulator = Duration::from_nanos(u64::try_from(rem_nanos).unwrap_or(0));
            self.total_dropped_ticks = self.total_dropped_ticks.saturating_add(ticks);
            (
                ticks,
                Duration::from_nanos(u64::try_from(dropped_nanos).unwrap_or(u64::MAX)),
            )
        } else {
            (0, Duration::ZERO)
        };

        let raw_alpha = self.accumulator.as_secs_f64() / self.fixed_dt.as_secs_f64();
        let alpha = if raw_alpha.is_finite() {
            raw_alpha.clamp(0.0, 1.0 - f64::EPSILON)
        } else {
            0.0
        };

        self.last_steps_executed = steps;
        self.last_alpha = alpha;

        FrameStepReport {
            frame_index: self.frame_index,
            steps,
            fixed_dt: self.fixed_dt,
            clamped,
            dropped_ticks,
            dropped_dt,
            alpha,
            paused: false,
        }
    }

    /// Returns a snapshot of cumulative frame statistics.
    pub fn stats(&self) -> FrameStats {
        FrameStats {
            frame_index: self.frame_index,
            tick_index: self.tick_index,
            last_frame_dt_ms: self.last_frame_dt_ms,
            last_steps_executed: self.last_steps_executed,
            last_alpha: self.last_alpha,
            total_clamped_frames: self.total_clamped_frames,
            total_dropped_ticks: self.total_dropped_ticks,
            paused: self.paused,
        }
    }
}

/// High-level engine execution loop driver combining [`FixedTimestepClock`]
/// with monotonic wall-clock tracking and idle sleep hints.
#[derive(Debug, Clone)]
pub struct EngineLoop {
    config: LoopConfig,
    clock: FixedTimestepClock,
    last_wall_instant: Option<Instant>,
    running: bool,
}

impl EngineLoop {
    /// Creates a new validated engine loop driver.
    pub fn new(config: LoopConfig) -> EngineResult<Self> {
        let clock = FixedTimestepClock::new(&config)?;
        Ok(Self {
            config,
            clock,
            last_wall_instant: None,
            running: false,
        })
    }

    /// Returns the loop configuration.
    pub fn config(&self) -> &LoopConfig {
        &self.config
    }

    /// Returns the fixed simulation tick duration.
    pub fn fixed_dt(&self) -> Duration {
        self.clock.fixed_dt()
    }

    /// Returns `true` if the loop has been started and not stopped.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// Returns `true` if the loop is currently paused.
    pub fn is_paused(&self) -> bool {
        self.clock.is_paused()
    }

    /// Returns an immutable reference to the underlying [`FixedTimestepClock`].
    pub fn clock(&self) -> &FixedTimestepClock {
        &self.clock
    }

    /// Returns a mutable reference to the underlying [`FixedTimestepClock`].
    pub fn clock_mut(&mut self) -> &mut FixedTimestepClock {
        &mut self.clock
    }

    /// Returns current frame statistics.
    pub fn stats(&self) -> FrameStats {
        self.clock.stats()
    }

    /// Marks the loop as running and resets the wall-clock baseline for the next tick.
    pub fn start(&mut self) {
        self.running = true;
        self.last_wall_instant = None;
        self.clock.resume();
    }

    /// Pauses simulation time accumulation.
    pub fn pause(&mut self) {
        self.clock.pause();
        self.last_wall_instant = None;
    }

    /// Resumes simulation time accumulation with a fresh wall-clock baseline.
    pub fn resume(&mut self) {
        self.clock.resume();
        self.last_wall_instant = None;
    }

    /// Stops the loop driver.
    pub fn stop(&mut self) {
        self.running = false;
        self.last_wall_instant = None;
    }

    /// Deterministically advances the loop using an explicit `wall_dt`.
    pub fn step_frame(&mut self, wall_dt: Duration) -> FrameStepReport {
        self.clock.step(wall_dt)
    }

    /// Advances the loop using a monotonic [`Instant`] sample.
    ///
    /// Immediately after `start()` or `resume()`, the first sample establishes the
    /// baseline with `wall_dt = Duration::ZERO` so no pause/startup burst occurs.
    pub fn tick_wall_clock(&mut self, now: Instant) -> FrameStepReport {
        let wall_dt = if self.clock.take_reset_wall_clock() {
            self.last_wall_instant = Some(now);
            Duration::ZERO
        } else {
            let prev = self.last_wall_instant.replace(now).unwrap_or(now);
            now.saturating_duration_since(prev)
        };
        self.clock.step(wall_dt)
    }

    /// Returns an optional sleep duration to meet `target_frame_hz` without busy-waiting.
    pub fn recommended_sleep(&self, frame_elapsed: Duration) -> Option<Duration> {
        let target = self.config.target_frame_dt()?;
        target.checked_sub(frame_elapsed).filter(|d| !d.is_zero())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_loop_config_is_valid_and_validates_bounds() {
        let cfg = LoopConfig::default();
        assert!(cfg.validate().is_ok());
        assert_eq!(cfg.fixed_tick_hz, 60);
        assert_eq!(cfg.fixed_dt(), Duration::from_nanos(16_666_666));

        assert!(matches!(
            LoopConfig {
                fixed_tick_hz: 0,
                ..cfg.clone()
            }
            .validate(),
            Err(ConfigError::InvalidFixedTickHz { value: 0, .. })
        ));
        assert!(matches!(
            LoopConfig {
                fixed_tick_hz: 1001,
                ..cfg.clone()
            }
            .validate(),
            Err(ConfigError::InvalidFixedTickHz { value: 1001, .. })
        ));
        assert!(matches!(
            LoopConfig {
                max_frame_dt_ms: 0,
                ..cfg.clone()
            }
            .validate(),
            Err(ConfigError::InvalidMaxFrameDtMs { value: 0, .. })
        ));
        assert!(matches!(
            LoopConfig {
                max_steps_per_frame: 0,
                ..cfg.clone()
            }
            .validate(),
            Err(ConfigError::InvalidMaxStepsPerFrame { value: 0, .. })
        ));
        assert!(matches!(
            LoopConfig {
                max_steps_per_frame: 33,
                ..cfg.clone()
            }
            .validate(),
            Err(ConfigError::InvalidMaxStepsPerFrame { value: 33, .. })
        ));
        assert!(matches!(
            LoopConfig {
                target_frame_hz: Some(0),
                ..cfg
            }
            .validate(),
            Err(ConfigError::InvalidTargetFrameHz { value: 0, .. })
        ));
    }

    #[test]
    fn fixed_dt_accuracy_across_common_rates() {
        for (hz, expected_ns) in [
            (20, 50_000_000),
            (60, 16_666_666),
            (120, 8_333_333),
            (240, 4_166_666),
        ] {
            let cfg = LoopConfig {
                fixed_tick_hz: hz,
                ..LoopConfig::default()
            };
            let clock = FixedTimestepClock::new(&cfg).unwrap();
            assert_eq!(clock.fixed_dt(), Duration::from_nanos(expected_ns));
        }
    }

    #[test]
    fn accumulator_remainder_and_alpha_stay_strictly_below_one() {
        let cfg = LoopConfig {
            fixed_tick_hz: 100, // exact 10ms ticks
            ..LoopConfig::default()
        };
        let mut clock = FixedTimestepClock::new(&cfg).unwrap();

        let r1 = clock.step(Duration::from_millis(25));
        assert_eq!(r1.steps, 2);
        assert_eq!(clock.accumulator(), Duration::from_millis(5));
        assert!((r1.alpha - 0.5).abs() < 1e-6);
        assert!(r1.alpha >= 0.0 && r1.alpha < 1.0);

        let r2 = clock.step(Duration::from_millis(5));
        assert_eq!(r2.steps, 1);
        assert_eq!(clock.accumulator(), Duration::ZERO);
        assert_eq!(r2.alpha, 0.0);
        assert_eq!(clock.stats().tick_index, 3);
    }

    #[test]
    fn clamps_max_frame_dt_and_prevents_spiral_of_death() {
        let cfg = LoopConfig {
            fixed_tick_hz: 100, // 10ms per tick
            max_frame_dt_ms: 100,
            max_steps_per_frame: 3,
            target_frame_hz: None,
        };
        let mut clock = FixedTimestepClock::new(&cfg).unwrap();

        // 5s spike clamped to 100ms (10 ticks), capped to 3 steps, 7 ticks dropped.
        let report = clock.step(Duration::from_secs(5));
        assert!(report.clamped);
        assert_eq!(report.steps, 3);
        assert_eq!(report.dropped_ticks, 7);
        assert_eq!(report.dropped_dt, Duration::from_millis(70));
        assert!(report.alpha >= 0.0 && report.alpha < 1.0);

        let stats = clock.stats();
        assert_eq!(stats.total_clamped_frames, 1);
        assert_eq!(stats.total_dropped_ticks, 7);
        assert_eq!(stats.tick_index, 3);
    }

    #[test]
    fn pause_and_resume_freeze_time_without_catch_up_burst() {
        let cfg = LoopConfig {
            fixed_tick_hz: 100,
            ..LoopConfig::default()
        };
        let mut engine_loop = EngineLoop::new(cfg).unwrap();
        let t0 = Instant::now();
        engine_loop.start();

        let r0 = engine_loop.tick_wall_clock(t0);
        assert_eq!(r0.steps, 0);

        let r1 = engine_loop.tick_wall_clock(t0 + Duration::from_millis(25));
        assert_eq!(r1.steps, 2);

        engine_loop.pause();
        assert!(engine_loop.is_paused());
        let paused_report = engine_loop.step_frame(Duration::from_secs(10));
        assert!(paused_report.paused);
        assert_eq!(paused_report.steps, 0);
        assert_eq!(engine_loop.stats().tick_index, 2);

        engine_loop.resume();
        let r_after = engine_loop.tick_wall_clock(t0 + Duration::from_secs(20));
        assert_eq!(r_after.steps, 0);
        assert_eq!(engine_loop.stats().tick_index, 2);

        let r_next =
            engine_loop.tick_wall_clock(t0 + Duration::from_secs(20) + Duration::from_millis(10));
        assert_eq!(r_next.steps, 1);
        assert_eq!(engine_loop.stats().tick_index, 3);
    }

    #[test]
    fn recommended_sleep_respects_target_frame_hz() {
        let cfg = LoopConfig {
            target_frame_hz: Some(100), // 10ms frame budget
            ..LoopConfig::default()
        };
        let engine_loop = EngineLoop::new(cfg).unwrap();
        assert_eq!(
            engine_loop.recommended_sleep(Duration::from_millis(4)),
            Some(Duration::from_millis(6))
        );
        assert_eq!(
            engine_loop.recommended_sleep(Duration::from_millis(10)),
            None
        );
        assert_eq!(
            engine_loop.recommended_sleep(Duration::from_millis(15)),
            None
        );

        let uncapped = EngineLoop::new(LoopConfig::default()).unwrap();
        assert_eq!(uncapped.recommended_sleep(Duration::from_millis(1)), None);
    }

    #[test]
    fn zero_delta_and_repeated_steps_behave_cleanly() {
        let mut clock = FixedTimestepClock::new(&LoopConfig::default()).unwrap();
        for _ in 0..10 {
            let r = clock.step(Duration::ZERO);
            assert_eq!(r.steps, 0);
            assert_eq!(r.alpha, 0.0);
            assert!(!r.clamped);
        }
        assert_eq!(clock.stats().frame_index, 10);
        assert_eq!(clock.stats().tick_index, 0);
    }
}

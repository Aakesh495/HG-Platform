//! Audio engine configuration, lifecycle state machine, format metadata, and bus identifiers.

use serde::{Deserialize, Serialize};

use crate::error::{AudioError, AudioResult};

/// Default output sample rate in Hz (`48 kHz`).
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;
/// Default stereo output channel count.
pub const DEFAULT_CHANNELS: u16 = 2;
/// Default callback buffer size in frames (`~10.67 ms` at `48 kHz`).
pub const DEFAULT_BUFFER_FRAMES: usize = 512;
/// Default fixed pre-allocated voice pool size.
pub const DEFAULT_MAX_VOICES: usize = 64;
/// Default bounded SPSC command queue capacity.
pub const DEFAULT_COMMAND_QUEUE_CAPACITY: usize = 1024;
/// Default bounded SPSC event queue capacity (Audio → Game).
pub const DEFAULT_EVENT_QUEUE_CAPACITY: usize = 512;
/// Default bounded SPSC reclaim queue capacity (Audio → Game, avoids dropping `Arc` in callback).
pub const DEFAULT_RECLAIM_QUEUE_CAPACITY: usize = 256;

/// Validated sample-rate range guarding untrusted headers and configs.
pub const MIN_SAMPLE_RATE: u32 = 8_000;
/// Upper bound sample rate (`384 kHz`).
pub const MAX_SAMPLE_RATE: u32 = 384_000;

/// Built-in mixer bus identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BusId {
    /// Final output mix bus feeding the output device.
    Master,
    /// Long-form music and soundtrack bus.
    Music,
    /// World and gameplay sound-effects bus.
    Sfx,
    /// Looping environmental/ambient soundscape bus.
    Ambient,
    /// Non-spatial user interface feedback bus.
    Ui,
}

impl BusId {
    /// Array index (`0..5`) for lock-free/zero-alloc bus table access.
    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Master => 0,
            Self::Music => 1,
            Self::Sfx => 2,
            Self::Ambient => 3,
            Self::Ui => 4,
        }
    }

    /// Total number of built-in buses.
    pub const COUNT: usize = 5;
}

/// Explicit lifecycle state of the HG Audio Engine runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioLifecycleState {
    /// Not yet initialized.
    Uninitialized,
    /// Initializing backend and pre-allocating buffers.
    Initializing,
    /// Ready to start playback.
    Ready,
    /// Output stream active and mixing.
    Running,
    /// Paused (callback outputs silence).
    Paused,
    /// Output device disconnected; awaiting owner-thread recovery.
    Recovering,
    /// Draining and tearing down resources.
    ShuttingDown,
    /// Fully stopped and cleaned up.
    Stopped,
}

impl AudioLifecycleState {
    /// Human-readable static name for error reporting.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Uninitialized => "uninitialized",
            Self::Initializing => "initializing",
            Self::Ready => "ready",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Recovering => "recovering",
            Self::ShuttingDown => "shutting_down",
            Self::Stopped => "stopped",
        }
    }
}

/// Interleaved `f32` PCM audio format descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioFormat {
    /// Samples per second per channel (`8_000..=384_000`).
    pub sample_rate: u32,
    /// Channel count (`1` = mono, `2` = stereo; valid `1..=8`).
    pub channels: u16,
}

impl Default for AudioFormat {
    fn default() -> Self {
        Self {
            sample_rate: DEFAULT_SAMPLE_RATE,
            channels: DEFAULT_CHANNELS,
        }
    }
}

impl AudioFormat {
    /// Validates sample rate and channel bounds.
    pub fn validate(self) -> AudioResult<Self> {
        if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&self.sample_rate) {
            return Err(AudioError::InvalidConfig {
                field: "sample_rate",
                message: format!(
                    "sample_rate {} must be in {MIN_SAMPLE_RATE}..={MAX_SAMPLE_RATE}",
                    self.sample_rate
                ),
            });
        }
        if !(1..=8).contains(&self.channels) {
            return Err(AudioError::InvalidConfig {
                field: "channels",
                message: format!("channels {} must be in 1..=8", self.channels),
            });
        }
        Ok(self)
    }
}

/// Validated runtime configuration for the HG Audio Engine.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioConfig {
    /// Output stream sample rate and channel layout.
    pub format: AudioFormat,
    /// Output callback buffer size in frames (`64..=4096`).
    pub buffer_frames: usize,
    /// Pre-allocated fixed voice pool capacity (`1..=512`).
    pub max_voices: usize,
    /// Bounded Game → Audio SPSC command queue capacity.
    pub command_queue_capacity: usize,
    /// Bounded Audio → Game SPSC event queue capacity.
    pub event_queue_capacity: usize,
    /// Bounded Audio → Game SPSC reclaim queue capacity.
    pub reclaim_queue_capacity: usize,
    /// Master headroom gain multiplier applied before final soft-clip limiting (`0.0..=2.0`).
    pub headroom_gain: f32,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            format: AudioFormat::default(),
            buffer_frames: DEFAULT_BUFFER_FRAMES,
            max_voices: DEFAULT_MAX_VOICES,
            command_queue_capacity: DEFAULT_COMMAND_QUEUE_CAPACITY,
            event_queue_capacity: DEFAULT_EVENT_QUEUE_CAPACITY,
            reclaim_queue_capacity: DEFAULT_RECLAIM_QUEUE_CAPACITY,
            headroom_gain: 0.9,
        }
    }
}

impl AudioConfig {
    /// Validates all configuration bounds.
    pub fn validate(mut self) -> AudioResult<Self> {
        self.format = self.format.validate()?;
        if !(64..=4096).contains(&self.buffer_frames) {
            return Err(AudioError::InvalidConfig {
                field: "buffer_frames",
                message: "buffer_frames must be in 64..=4096".to_owned(),
            });
        }
        if !(1..=512).contains(&self.max_voices) {
            return Err(AudioError::InvalidConfig {
                field: "max_voices",
                message: "max_voices must be in 1..=512".to_owned(),
            });
        }
        if self.command_queue_capacity < 8
            || self.event_queue_capacity < 8
            || self.reclaim_queue_capacity < 8
        {
            return Err(AudioError::InvalidConfig {
                field: "queue_capacity",
                message: "all SPSC queue capacities must be >= 8".to_owned(),
            });
        }
        if !self.headroom_gain.is_finite() || !(0.0..=2.0).contains(&self.headroom_gain) {
            return Err(AudioError::InvalidConfig {
                field: "headroom_gain",
                message: "headroom_gain must be finite and in [0.0, 2.0]".to_owned(),
            });
        }
        Ok(self)
    }
}

/// Denormal flush helper preventing x86-64 microcode slowdown spikes inside DSP feedback loops.
#[inline]
pub fn flush_denormal(x: f32) -> f32 {
    if x.abs() < 1.0e-20 {
        0.0
    } else {
        x
    }
}

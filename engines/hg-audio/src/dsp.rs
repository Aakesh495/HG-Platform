//! Real-time-safe audio DSP effects with denormal flushing and pre-allocated state buffers.

use std::f32::consts::PI;

use crate::config::flush_denormal;
use crate::error::{AudioError, AudioResult};

/// Real-time-safe in-place stereo effect operating on interleaved `f32` frames.
/// Implementations must never allocate, lock, or block inside [`Self::process`].
pub trait AudioEffect: Send + 'static {
    /// Processes interleaved stereo samples (`samples.len()` must be even).
    fn process(&mut self, samples: &mut [f32]);
    /// Resets internal filter/delay state to silence.
    fn reset(&mut self);
}

/// Biquad filter mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterMode {
    /// Second-order Butterworth/RBJ low-pass filter.
    LowPass,
    /// Second-order Butterworth/RBJ high-pass filter.
    HighPass,
}

/// Real-time-safe stereo biquad filter (direct-form II transposed) with denormal flush.
#[derive(Debug, Clone)]
pub struct BiquadFilter {
    mode: FilterMode,
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: [f32; 2],
    z2: [f32; 2],
}

impl BiquadFilter {
    /// Builds and validates a stereo biquad filter.
    pub fn new(mode: FilterMode, cutoff_hz: f32, q: f32, sample_rate: u32) -> AudioResult<Self> {
        let mut f = Self {
            mode,
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: [0.0; 2],
            z2: [0.0; 2],
        };
        f.set_params(cutoff_hz, q, sample_rate)?;
        Ok(f)
    }

    /// Recomputes RBJ biquad coefficients safely, rejecting invalid cutoff/Q values.
    pub fn set_params(&mut self, cutoff_hz: f32, q: f32, sample_rate: u32) -> AudioResult<()> {
        let nyquist = sample_rate as f32 * 0.49;
        if !cutoff_hz.is_finite() || cutoff_hz < 10.0 || cutoff_hz > nyquist {
            return Err(AudioError::InvalidConfig {
                field: "cutoff_hz",
                message: format!("cutoff_hz must be in [10.0, {nyquist}]"),
            });
        }
        if !q.is_finite() || q <= 0.05 || q > 20.0 {
            return Err(AudioError::InvalidConfig {
                field: "q",
                message: "Q factor must be finite and in (0.05, 20.0]".to_owned(),
            });
        }
        let w0 = 2.0 * PI * cutoff_hz / sample_rate as f32;
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;

        let (b0, b1, b2) = match self.mode {
            FilterMode::LowPass => {
                let half = (1.0 - cos_w0) * 0.5;
                (half, 1.0 - cos_w0, half)
            }
            FilterMode::HighPass => {
                let half = (1.0 + cos_w0) * 0.5;
                (half, -(1.0 + cos_w0), half)
            }
        };
        self.b0 = b0 / a0;
        self.b1 = b1 / a0;
        self.b2 = b2 / a0;
        self.a1 = (-2.0 * cos_w0) / a0;
        self.a2 = (1.0 - alpha) / a0;
        Ok(())
    }
}

impl AudioEffect for BiquadFilter {
    fn process(&mut self, samples: &mut [f32]) {
        for frame in samples.as_chunks_mut::<2>().0 {
            for ch in 0..2 {
                let x = if frame[ch].is_finite() {
                    frame[ch]
                } else {
                    0.0
                };
                let y = self.b0 * x + self.z1[ch];
                self.z1[ch] = flush_denormal(self.b1 * x - self.a1 * y + self.z2[ch]);
                self.z2[ch] = flush_denormal(self.b2 * x - self.a2 * y);
                frame[ch] = if y.is_finite() { y } else { 0.0 };
            }
        }
    }

    fn reset(&mut self) {
        self.z1 = [0.0; 2];
        self.z2 = [0.0; 2];
    }
}

/// Pre-allocated stereo feedback delay line (zero callback allocations).
#[derive(Debug, Clone)]
pub struct FeedbackDelay {
    buffer: Vec<[f32; 2]>,
    write_pos: usize,
    feedback: f32,
    wet: f32,
}

impl FeedbackDelay {
    /// Creates a delay effect with `delay_frames >= 1`, `feedback` in `[0.0, 0.95]`, `wet` in `[0.0, 1.0]`.
    pub fn new(delay_frames: usize, feedback: f32, wet: f32) -> AudioResult<Self> {
        if delay_frames == 0 || delay_frames > 192_000 {
            return Err(AudioError::InvalidConfig {
                field: "delay_frames",
                message: "delay_frames must be in 1..=192_000".to_owned(),
            });
        }
        if !feedback.is_finite() || !(0.0..=0.95).contains(&feedback) {
            return Err(AudioError::InvalidConfig {
                field: "feedback",
                message: "feedback must be in [0.0, 0.95]".to_owned(),
            });
        }
        if !wet.is_finite() || !(0.0..=1.0).contains(&wet) {
            return Err(AudioError::InvalidConfig {
                field: "wet",
                message: "wet mix must be in [0.0, 1.0]".to_owned(),
            });
        }
        Ok(Self {
            buffer: vec![[0.0; 2]; delay_frames],
            write_pos: 0,
            feedback,
            wet,
        })
    }
}

impl AudioEffect for FeedbackDelay {
    fn process(&mut self, samples: &mut [f32]) {
        let len = self.buffer.len();
        let dry = 1.0 - self.wet;
        for frame in samples.as_chunks_mut::<2>().0 {
            let delayed = self.buffer[self.write_pos];
            for ch in 0..2 {
                let x = if frame[ch].is_finite() {
                    frame[ch]
                } else {
                    0.0
                };
                let stored = flush_denormal(x + delayed[ch] * self.feedback);
                self.buffer[self.write_pos][ch] = stored.clamp(-4.0, 4.0);
                frame[ch] = x * dry + delayed[ch] * self.wet;
            }
            self.write_pos += 1;
            if self.write_pos == len {
                self.write_pos = 0;
            }
        }
    }

    fn reset(&mut self) {
        self.buffer.fill([0.0; 2]);
        self.write_pos = 0;
    }
}

/// Lightweight pre-allocated Schroeder stereo reverb (4 parallel comb filters + wet/dry mix).
#[derive(Debug, Clone)]
pub struct SimpleReverb {
    combs: [FeedbackDelay; 4],
    wet: f32,
}

impl SimpleReverb {
    /// Creates a lightweight reverb scaled for `sample_rate` (e.g., `48_000 Hz`).
    pub fn new(sample_rate: u32, room_feedback: f32, wet: f32) -> AudioResult<Self> {
        let scale = sample_rate as f32 / 48_000.0;
        let fb = room_feedback.clamp(0.0, 0.9);
        let wet_c = wet.clamp(0.0, 1.0);
        let delays = [
            ((1557.0 * scale) as usize).max(16),
            ((1617.0 * scale) as usize).max(16),
            ((1491.0 * scale) as usize).max(16),
            ((1422.0 * scale) as usize).max(16),
        ];
        Ok(Self {
            combs: [
                FeedbackDelay::new(delays[0], fb, 1.0)?,
                FeedbackDelay::new(delays[1], fb, 1.0)?,
                FeedbackDelay::new(delays[2], fb, 1.0)?,
                FeedbackDelay::new(delays[3], fb, 1.0)?,
            ],
            wet: wet_c,
        })
    }
}

impl AudioEffect for SimpleReverb {
    fn process(&mut self, samples: &mut [f32]) {
        let dry = 1.0 - self.wet;
        for frame in samples.as_chunks_mut::<2>().0 {
            let x0 = frame[0];
            let x1 = frame[1];
            let mut sum0 = 0.0f32;
            let mut sum1 = 0.0f32;
            for comb in &mut self.combs {
                let mut pair = [x0, x1];
                comb.process(&mut pair);
                sum0 += pair[0];
                sum1 += pair[1];
            }
            frame[0] = x0 * dry + (sum0 * 0.25) * self.wet;
            frame[1] = x1 * dry + (sum1 * 0.25) * self.wet;
        }
    }

    fn reset(&mut self) {
        for comb in &mut self.combs {
            comb.reset();
        }
    }
}

/// Branchless smooth soft-clipping limiter guaranteeing finite output within `[-1.0, 1.0]`.
#[inline]
pub fn soft_clip(sample: f32) -> f32 {
    if !sample.is_finite() {
        return 0.0;
    }
    sample.tanh()
}

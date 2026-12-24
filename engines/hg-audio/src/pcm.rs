//! Interleaved `f32` PCM audio buffer and validated pure-Rust RIFF/WAV decoder.

use crate::config::{AudioFormat, MAX_SAMPLE_RATE, MIN_SAMPLE_RATE};
use crate::error::{AudioError, AudioResult};

/// Default safety ceiling for decoded PCM samples per single asset (`16M` floats = `64 MiB`).
pub const MAX_DECODED_SAMPLES: usize = 16 * 1024 * 1024;

/// Immutable interleaved `f32` PCM buffer suitable for sharing via `Arc<AudioBuffer>`.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioBuffer {
    /// Sample rate and channel count.
    pub format: AudioFormat,
    /// Interleaved finite `f32` samples clamped to `[-1.0, 1.0]` when decoded from untrusted input.
    pub samples: Vec<f32>,
}

impl AudioBuffer {
    /// Constructs a validated PCM buffer.
    pub fn new(format: AudioFormat, samples: Vec<f32>) -> AudioResult<Self> {
        let fmt = format.validate()?;
        if samples.len() > MAX_DECODED_SAMPLES {
            return Err(AudioError::DecodeFailed(format!(
                "decoded sample count {} exceeds limit {MAX_DECODED_SAMPLES}",
                samples.len()
            )));
        }
        if !samples.len().is_multiple_of(fmt.channels as usize) {
            return Err(AudioError::DecodeFailed(
                "sample count is not a multiple of channel count".to_owned(),
            ));
        }
        Ok(Self {
            format: fmt,
            samples,
        })
    }

    /// Generates a deterministic sine wave test tone (useful for automated tests and benchmarks).
    pub fn sine_wave(
        format: AudioFormat,
        frequency_hz: f32,
        duration_secs: f32,
        amplitude: f32,
    ) -> AudioResult<Self> {
        let fmt = format.validate()?;
        let frames = (fmt.sample_rate as f32 * duration_secs).round().max(1.0) as usize;
        let total = frames
            .checked_mul(fmt.channels as usize)
            .ok_or_else(|| AudioError::DecodeFailed("sample count overflow".to_owned()))?;
        let mut samples = Vec::with_capacity(total);
        for f in 0..frames {
            let t = f as f32 / fmt.sample_rate as f32;
            let s = (2.0 * std::f32::consts::PI * frequency_hz * t).sin() * amplitude;
            for _ in 0..fmt.channels {
                samples.push(s);
            }
        }
        Self::new(fmt, samples)
    }

    /// Number of audio frames (`samples.len() / channels`).
    #[inline]
    pub fn frame_count(&self) -> usize {
        self.samples.len() / self.format.channels as usize
    }

    /// Duration in seconds.
    #[inline]
    pub fn duration_secs(&self) -> f64 {
        self.frame_count() as f64 / self.format.sample_rate as f64
    }

    /// Estimated CPU memory bytes occupied by PCM samples.
    #[inline]
    pub fn cpu_bytes(&self) -> u64 {
        (self.samples.capacity() * std::mem::size_of::<f32>()) as u64
    }
}

/// Validates and decodes an untrusted RIFF/WAV file supporting PCM 16-bit integer (`tag = 1`)
/// and IEEE `f32` (`tag = 3`). Sanitizes non-finite `f32` samples to `0.0`.
pub fn decode_wav(bytes: &[u8]) -> AudioResult<AudioBuffer> {
    if bytes.len() < 44 {
        return Err(AudioError::DecodeFailed(
            "WAV buffer shorter than 44-byte header".to_owned(),
        ));
    }
    if &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(AudioError::DecodeFailed(
            "missing RIFF/WAVE magic header".to_owned(),
        ));
    }

    let mut pos = 12usize;
    let mut fmt_info: Option<(u16, u16, u32, u16)> = None; // (audio_fmt, channels, sample_rate, bits)
    let mut data_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let chunk_id = &bytes[pos..pos + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        pos += 8;
        let Some(end) = pos.checked_add(chunk_size) else {
            return Err(AudioError::DecodeFailed(
                "WAV chunk size overflow".to_owned(),
            ));
        };
        if end > bytes.len() {
            return Err(AudioError::DecodeFailed(
                "WAV chunk extends past end of file".to_owned(),
            ));
        }
        let payload = &bytes[pos..end];
        if chunk_id == b"fmt " {
            if payload.len() < 16 {
                return Err(AudioError::DecodeFailed(
                    "truncated WAV fmt chunk".to_owned(),
                ));
            }
            let audio_fmt = u16::from_le_bytes([payload[0], payload[1]]);
            let channels = u16::from_le_bytes([payload[2], payload[3]]);
            let sample_rate = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
            let bits = u16::from_le_bytes([payload[14], payload[15]]);
            fmt_info = Some((audio_fmt, channels, sample_rate, bits));
        } else if chunk_id == b"data" {
            data_slice = Some(payload);
        }
        // RIFF chunks are word-aligned (padded to even byte boundary).
        pos = end.saturating_add(chunk_size & 1);
    }

    let (audio_fmt, channels, sample_rate, bits) =
        fmt_info.ok_or_else(|| AudioError::DecodeFailed("WAV missing fmt chunk".to_owned()))?;
    let data =
        data_slice.ok_or_else(|| AudioError::DecodeFailed("WAV missing data chunk".to_owned()))?;
    if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&sample_rate) {
        return Err(AudioError::DecodeFailed(format!(
            "unsupported WAV sample rate {sample_rate}"
        )));
    }
    let format = AudioFormat {
        sample_rate,
        channels,
    }
    .validate()?;

    let samples = match (audio_fmt, bits) {
        (1, 16) => {
            if !data.len().is_multiple_of(2) {
                return Err(AudioError::DecodeFailed(
                    "WAV PCM16 data length not even".to_owned(),
                ));
            }
            let count = data.len() / 2;
            if count > MAX_DECODED_SAMPLES {
                return Err(AudioError::DecodeFailed(
                    "WAV exceeds maximum decoded sample limit".to_owned(),
                ));
            }
            let mut out = Vec::with_capacity(count);
            for pair in data.as_chunks::<2>().0 {
                out.push(i16::from_le_bytes(*pair) as f32 / 32_768.0);
            }
            out
        }
        (3, 32) => {
            if !data.len().is_multiple_of(4) {
                return Err(AudioError::DecodeFailed(
                    "WAV float32 data length not multiple of 4".to_owned(),
                ));
            }
            let count = data.len() / 4;
            if count > MAX_DECODED_SAMPLES {
                return Err(AudioError::DecodeFailed(
                    "WAV exceeds maximum decoded sample limit".to_owned(),
                ));
            }
            let mut out = Vec::with_capacity(count);
            for quad in data.as_chunks::<4>().0 {
                let s = f32::from_le_bytes(*quad);
                out.push(if s.is_finite() {
                    s.clamp(-1.0, 1.0)
                } else {
                    0.0
                });
            }
            out
        }
        _ => {
            return Err(AudioError::DecodeFailed(format!(
                "unsupported WAV format tag={audio_fmt} bits={bits} (supported: PCM16, Float32)"
            )));
        }
    };

    AudioBuffer::new(format, samples)
}

/// Encodes an [`AudioBuffer`] into a valid RIFF/WAV PCM16 byte vector (useful for tests/fixtures).
pub fn encode_wav_pcm16(buf: &AudioBuffer) -> Vec<u8> {
    let data_len = (buf.samples.len() * 2) as u32;
    let riff_len = 36 + data_len;
    let byte_rate = buf.format.sample_rate * buf.format.channels as u32 * 2;
    let block_align = buf.format.channels * 2;

    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_len.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&buf.format.channels.to_le_bytes());
    out.extend_from_slice(&buf.format.sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for &s in &buf.samples {
        let clamped = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        out.extend_from_slice(&((clamped * 32_767.0) as i16).to_le_bytes());
    }
    out
}

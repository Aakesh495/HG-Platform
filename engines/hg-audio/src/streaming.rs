//! Bounded ring-buffered music streaming with loop points, backpressure, and cancellation.

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rtrb::{Consumer, Producer, RingBuffer};

use crate::error::{AudioError, AudioResult};

/// Default bounded streaming buffer size (`16,384` interleaved `f32` samples = `64 KiB`).
pub const DEFAULT_STREAM_RING_SAMPLES: usize = 16_384;

/// Producer side of a bounded PCM music stream (runs on a background worker thread).
pub struct AudioStreamProducer {
    tx: Producer<f32>,
    cancelled: Arc<AtomicBool>,
    eof: Arc<AtomicBool>,
    chunk_bytes: Vec<u8>,
}

/// Consumer side of a bounded PCM music stream (read without blocking or allocation).
pub struct AudioStreamConsumer {
    rx: Consumer<f32>,
    cancelled: Arc<AtomicBool>,
    eof: Arc<AtomicBool>,
    capacity: usize,
}

/// Creates a bounded lock-free streaming ring pair (`capacity` samples in `f32`).
pub fn create_stream_ring(
    capacity: usize,
) -> AudioResult<(AudioStreamProducer, AudioStreamConsumer)> {
    if capacity < 256 {
        return Err(AudioError::InvalidConfig {
            field: "stream_ring_capacity",
            message: "stream_ring_capacity must be >= 256".to_owned(),
        });
    }
    let (tx, rx) = RingBuffer::new(capacity);
    let cancelled = Arc::new(AtomicBool::new(false));
    let eof = Arc::new(AtomicBool::new(false));
    Ok((
        AudioStreamProducer {
            tx,
            cancelled: Arc::clone(&cancelled),
            eof: Arc::clone(&eof),
            chunk_bytes: vec![0u8; 4096],
        },
        AudioStreamConsumer {
            rx,
            cancelled,
            eof,
            capacity,
        },
    ))
}

impl AudioStreamProducer {
    /// Refills available slots in the bounded ring from a little-endian `i16` PCM reader.
    /// Returns the number of samples pushed (0 when ring is full / backpressure applies).
    pub fn refill_pcm16<R: Read>(&mut self, reader: &mut R) -> AudioResult<usize> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(AudioError::Stream("stream cancelled".to_owned()));
        }
        let free_samples = self.tx.slots();
        if free_samples == 0 {
            return Ok(0); // explicit backpressure
        }
        let max_bytes = (free_samples * 2).min(self.chunk_bytes.len()) & !1;
        if max_bytes == 0 {
            return Ok(0);
        }
        let read = reader
            .read(&mut self.chunk_bytes[..max_bytes])
            .map_err(|e| AudioError::Stream(format!("stream read failed: {e}")))?;
        if read == 0 {
            self.eof.store(true, Ordering::Release);
            return Ok(0);
        }
        let mut pushed = 0usize;
        for pair in self.chunk_bytes[..read].as_chunks::<2>().0 {
            let s = i16::from_le_bytes(*pair) as f32 / 32_768.0;
            if self.tx.push(s).is_err() {
                break;
            }
            pushed += 1;
        }
        Ok(pushed)
    }

    /// Signals cooperative cancellation.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    /// Resets EOF flag (e.g., when seeking back to a loop point).
    pub fn reset_eof(&self) {
        self.eof.store(false, Ordering::Release);
    }
}

impl AudioStreamConsumer {
    /// Reads up to `out.len()` samples without blocking. Returns count of samples filled
    /// (pads remaining with `0.0` on underrun/EOF and returns `false` if starved before EOF).
    pub fn read_samples(&mut self, out: &mut [f32]) -> (usize, bool) {
        let mut filled = 0usize;
        for sample in out.iter_mut() {
            match self.rx.pop() {
                Ok(s) => {
                    *sample = if s.is_finite() { s } else { 0.0 };
                    filled += 1;
                }
                Err(_) => {
                    *sample = 0.0;
                }
            }
        }
        let underrun = filled < out.len()
            && !self.eof.load(Ordering::Acquire)
            && !self.cancelled.load(Ordering::Acquire);
        (filled, underrun)
    }

    /// Returns `true` when the stream hit EOF and all buffered samples have drained.
    pub fn is_finished(&self) -> bool {
        self.eof.load(Ordering::Acquire) && self.rx.slots() == 0
    }

    /// Current buffered sample count divided by ring capacity (`0.0..=1.0`).
    pub fn fill_ratio(&self) -> f32 {
        self.rx.slots() as f32 / self.capacity as f32
    }

    /// Signals cooperative cancellation.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

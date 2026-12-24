//! Generational voice handles and pre-allocated fixed voice pool.

use std::num::NonZeroU32;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::config::BusId;
use crate::pcm::AudioBuffer;
use crate::spatial::SpatialParams;

/// Generational handle referencing a slot inside the fixed voice pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct VoiceHandle {
    /// Pool slot index.
    pub slot: u32,
    /// Non-zero generation preventing stale control commands after voice reuse.
    pub generation: NonZeroU32,
}

/// Current playback state of a voice slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceState {
    /// Slot is free.
    Idle,
    /// Actively rendering samples.
    Playing,
    /// Paused (retains playhead position).
    Paused,
}

/// Internal voice slot owned exclusively by the real-time audio callback after `Play`.
pub struct VoiceSlot {
    /// Current generation counter.
    pub generation: NonZeroU32,
    /// Playback state.
    pub state: VoiceState,
    /// Active PCM buffer (returned via reclaim ring on finish/stop).
    pub buffer: Option<Arc<AudioBuffer>>,
    /// Fractional playhead position in source frames.
    pub playhead_frame: f64,
    /// Target mixer bus.
    pub bus: BusId,
    /// Linear volume gain.
    pub gain: f32,
    /// Stereo pan in `[-1.0, 1.0]`.
    pub pan: f32,
    /// Base playback pitch/speed ratio (`> 0.0`).
    pub pitch: f32,
    /// Looping flag.
    pub looping: bool,
    /// Optional 3D spatial parameters.
    pub spatial: Option<SpatialParams>,
}

impl VoiceSlot {
    /// Creates an empty idle voice slot.
    pub fn idle() -> Self {
        Self {
            generation: NonZeroU32::MIN,
            state: VoiceState::Idle,
            buffer: None,
            playhead_frame: 0.0,
            bus: BusId::Sfx,
            gain: 1.0,
            pan: 0.0,
            pitch: 1.0,
            looping: false,
            spatial: None,
        }
    }
}

/// Game-thread generational slot allocator mirroring the audio callback's fixed pool size.
pub struct VoiceAllocator {
    generations: Vec<NonZeroU32>,
    occupied: Vec<bool>,
    cursor: usize,
}

impl VoiceAllocator {
    /// Creates a fixed-size allocator supporting `max_voices` concurrent slots.
    pub fn new(max_voices: usize) -> Self {
        Self {
            generations: vec![NonZeroU32::MIN; max_voices],
            occupied: vec![false; max_voices],
            cursor: 0,
        }
    }

    /// Reserves a free voice slot and returns its generational [`VoiceHandle`].
    pub fn allocate(&mut self) -> Option<VoiceHandle> {
        let len = self.occupied.len();
        for offset in 0..len {
            let idx = (self.cursor + offset) % len;
            if !self.occupied[idx] {
                self.occupied[idx] = true;
                self.cursor = (idx + 1) % len;
                return Some(VoiceHandle {
                    slot: idx as u32,
                    generation: self.generations[idx],
                });
            }
        }
        None
    }

    /// Releases a voice handle when the callback emits `VoiceFinished` or `VoiceStopped`.
    pub fn release(&mut self, handle: VoiceHandle) {
        let idx = handle.slot as usize;
        if let Some(occ) = self.occupied.get_mut(idx) {
            if *occ && self.generations[idx] == handle.generation {
                *occ = false;
                if let Some(next_gen) = self.generations[idx].checked_add(1) {
                    self.generations[idx] = next_gen;
                }
            }
        }
    }

    /// Marks all slots free (call after `URGENT_STOP_ALL` or reset).
    pub fn clear_all(&mut self) {
        for i in 0..self.occupied.len() {
            if self.occupied[i] {
                self.occupied[i] = false;
                if let Some(next_gen) = self.generations[i].checked_add(1) {
                    self.generations[i] = next_gen;
                }
            }
        }
    }

    /// Number of currently reserved voices.
    pub fn occupied_count(&self) -> usize {
        self.occupied.iter().filter(|&&o| o).count()
    }
}

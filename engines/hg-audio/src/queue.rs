//! Real-time-safe bounded SPSC command, event, and deferred-reclamation queues backed by `rtrb`.
//!
//! ## Safety & Ownership Contract
//! - **Command queue (Game → Audio):** Single producer on game thread; single consumer inside
//!   audio callback. Overflow increments `dropped_commands` and returns `Err(QueueFull)` without
//!   blocking.
//! - **Urgent flags (`AtomicBool`):** `URGENT_STOP_ALL`, `URGENT_PAUSE`, `URGENT_SHUTDOWN` are
//!   checked **before** draining the command ring every callback so stop/shutdown can **never**
//!   be lost even if the ring is full.
//! - **Event queue (Audio → Game):** Reports `VoiceFinished` and `StreamStarved` without locking.
//! - **Reclaim queue (Audio → Game):** Finished `Arc<AudioBuffer>` handles are sent back to the
//!   game thread for deallocation so the audio callback never calls the OS allocator's `free`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use rtrb::{Consumer, Producer, RingBuffer};

use crate::config::BusId;
use crate::error::{AudioError, AudioResult};
use crate::pcm::AudioBuffer;
use crate::spatial::{ListenerState, SpatialParams};
use crate::voice::VoiceHandle;

/// Real-time command sent from the game thread to the audio callback.
pub enum AudioCommand {
    /// Starts playing an `Arc<AudioBuffer>` inside a reserved voice slot.
    Play {
        /// Pre-assigned generational voice handle.
        handle: VoiceHandle,
        /// Decoded PCM buffer (dropped later via reclaim queue, never in callback).
        buffer: Arc<AudioBuffer>,
        /// Target mixer bus.
        bus: BusId,
        /// Linear gain (`>= 0.0`).
        gain: f32,
        /// Stereo pan (`-1.0` left .. `+1.0` right).
        pan: f32,
        /// Playback speed/pitch ratio (`> 0.0`).
        pitch: f32,
        /// Whether to loop continuously.
        looping: bool,
        /// Optional initial spatial parameters (`None` = 2D non-spatial).
        spatial: Option<SpatialParams>,
    },
    /// Pauses an active voice.
    Pause(VoiceHandle),
    /// Resumes a paused voice.
    Resume(VoiceHandle),
    /// Stops an active voice and sends its buffer to the reclaim queue.
    Stop(VoiceHandle),
    /// Updates per-voice gain.
    SetVoiceGain {
        /// Target voice.
        handle: VoiceHandle,
        /// Linear gain (`>= 0.0`).
        gain: f32,
    },
    /// Updates per-voice stereo pan.
    SetVoicePan {
        /// Target voice.
        handle: VoiceHandle,
        /// Pan in `[-1.0, 1.0]`.
        pan: f32,
    },
    /// Updates per-voice 3D spatial parameters.
    SetVoiceSpatial {
        /// Target voice.
        handle: VoiceHandle,
        /// Spatial position/velocity/attenuation config.
        params: SpatialParams,
    },
    /// Updates active listener transform and velocity.
    SetListener(ListenerState),
    /// Updates a mixer bus linear gain.
    SetBusGain {
        /// Target bus.
        bus: BusId,
        /// Linear gain (`>= 0.0`).
        gain: f32,
    },
    /// Updates a mixer bus mute state.
    SetBusMute {
        /// Target bus.
        bus: BusId,
        /// Muted flag.
        muted: bool,
    },
    /// Triggers a linear fade on a mixer bus.
    StartBusFade {
        /// Target bus.
        bus: BusId,
        /// Target linear gain.
        target_gain: f32,
        /// Fade duration in seconds.
        duration_secs: f32,
    },
}

/// Real-time event emitted from the audio callback back to the game thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioEvent {
    /// Non-looping voice finished playing naturally.
    VoiceFinished(VoiceHandle),
    /// Voice was explicitly stopped or replaced.
    VoiceStopped(VoiceHandle),
    /// Output callback detected a stream underrun or buffer shortfall.
    Underrun,
}

/// Atomic urgent control flags and lock-free diagnostics shared between game & audio threads.
#[derive(Default)]
pub struct AudioSharedFlags {
    /// Stops and silences all voices immediately before draining normal commands.
    pub urgent_stop_all: AtomicBool,
    /// Pauses output (renders silence).
    pub urgent_pause: AtomicBool,
    /// Signals callback shutdown (renders silence and ignores new playback).
    pub urgent_shutdown: AtomicBool,
    /// Set by backend error callback when output device disconnects (`!Send` recovery trigger).
    pub device_disconnected: AtomicBool,
    /// Cumulative dropped non-urgent commands due to full queue.
    pub dropped_commands: AtomicU64,
    /// Cumulative dropped callback events due to full queue.
    pub dropped_events: AtomicU64,
    /// Cumulative output underruns observed.
    pub underrun_count: AtomicU64,
    /// Last callback duration in microseconds.
    pub last_callback_us: AtomicU64,
    /// Last mixer processing duration in microseconds.
    pub last_mixer_us: AtomicU64,
    /// Current active playing voices snapshot.
    pub active_voices: AtomicU64,
}

impl AudioSharedFlags {
    /// Creates zeroed shared flags wrapped in an `Arc`.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
}

/// Game-thread endpoints of the real-time SPSC channels.
pub struct GameQueueEnd {
    /// Command producer (Game → Audio).
    pub cmd_tx: Producer<AudioCommand>,
    /// Event consumer (Audio → Game).
    pub evt_rx: Consumer<AudioEvent>,
    /// Reclaim consumer dropping finished `Arc<AudioBuffer>` off the audio thread.
    pub reclaim_rx: Consumer<Arc<AudioBuffer>>,
    /// Configured command queue capacity.
    pub cmd_capacity: usize,
    /// Shared urgent flags and atomic stats.
    pub flags: Arc<AudioSharedFlags>,
}

impl GameQueueEnd {
    /// Sends a command without blocking, recording drops if the bounded queue is full.
    pub fn try_send(&mut self, cmd: AudioCommand) -> AudioResult<()> {
        self.cmd_tx.push(cmd).map_err(|_| {
            self.flags.dropped_commands.fetch_add(1, Ordering::Relaxed);
            AudioError::QueueFull {
                queue: "command",
                capacity: self.cmd_capacity,
            }
        })
    }

    /// Drains finished `Arc<AudioBuffer>` values so heap deallocation happens on the game thread.
    pub fn reclaim_buffers(&mut self) -> usize {
        let mut count = 0usize;
        while let Ok(buf) = self.reclaim_rx.pop() {
            drop(buf);
            count += 1;
        }
        count
    }

    /// Drains pending callback events without blocking.
    pub fn drain_events(&mut self, out: &mut Vec<AudioEvent>) {
        while let Ok(ev) = self.evt_rx.pop() {
            out.push(ev);
        }
    }

    /// Approximate number of queued commands currently awaiting the audio callback.
    pub fn queued_commands(&self) -> usize {
        self.cmd_capacity.saturating_sub(self.cmd_tx.slots())
    }
}

/// Audio-callback endpoints of the real-time SPSC channels.
pub struct AudioQueueEnd {
    /// Command consumer (Game → Audio).
    pub cmd_rx: Consumer<AudioCommand>,
    /// Event producer (Audio → Game).
    pub evt_tx: Producer<AudioEvent>,
    /// Reclaim producer returning finished `Arc<AudioBuffer>` handles to game thread.
    pub reclaim_tx: Producer<Arc<AudioBuffer>>,
    /// Shared urgent flags and atomic stats.
    pub flags: Arc<AudioSharedFlags>,
}

impl AudioQueueEnd {
    /// Emits an event without blocking or allocating.
    #[inline]
    pub fn emit_event(&mut self, ev: AudioEvent) {
        if self.evt_tx.push(ev).is_err() {
            self.flags.dropped_events.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Sends a finished `Arc<AudioBuffer>` back to the game thread for deallocation.
    /// Wait-free; if reclaim ring is temporarily full, caller should leave it parked until next tick.
    #[inline]
    pub fn try_reclaim(&mut self, buf: Arc<AudioBuffer>) -> Result<(), Arc<AudioBuffer>> {
        self.reclaim_tx.push(buf).map_err(|e| match e {
            rtrb::PushError::Full(v) => v,
        })
    }
}

/// Constructs paired bounded SPSC queues connecting game thread and real-time audio callback.
pub fn create_audio_queues(
    cmd_capacity: usize,
    evt_capacity: usize,
    reclaim_capacity: usize,
) -> (GameQueueEnd, AudioQueueEnd) {
    let (cmd_tx, cmd_rx) = RingBuffer::new(cmd_capacity);
    let (evt_tx, evt_rx) = RingBuffer::new(evt_capacity);
    let (reclaim_tx, reclaim_rx) = RingBuffer::new(reclaim_capacity);
    let flags = AudioSharedFlags::new();
    (
        GameQueueEnd {
            cmd_tx,
            evt_rx,
            reclaim_rx,
            cmd_capacity,
            flags: Arc::clone(&flags),
        },
        AudioQueueEnd {
            cmd_rx,
            evt_tx,
            reclaim_tx,
            flags,
        },
    )
}

//! `hg-core::Subsystem` integration and `hg-resource::ResourceImporter` for WAV PCM assets.

use std::any::Any;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use hg_core::{
    EngineError, EngineResult, Subsystem, SubsystemContext, SubsystemDescriptor, SubsystemId,
};
use hg_performance::Gauge;
use hg_resource::{
    content_sha256_hex, AssetId, DecodedPayload, ResourceError, ResourceImporter, ResourceKind,
    ResourceResult,
};

use crate::config::{AudioConfig, AudioLifecycleState, BusId};
use crate::device::{AudioBackend, NullAudioBackend};
use crate::diagnostics::AudioDiagnosticsSnapshot;
use crate::error::{AudioError, AudioResult};
use crate::pcm::{decode_wav, AudioBuffer};
use crate::queue::{AudioCommand, AudioEvent, AudioQueueEnd, GameQueueEnd};
use crate::spatial::{ListenerState, SpatialParams};
use crate::voice::{VoiceAllocator, VoiceHandle};

/// Stable [`SubsystemId`] used when mounting [`AudioEngineSubsystem`] into `hg-core::Engine`.
pub const AUDIO_ENGINE_SUBSYSTEM_ID: SubsystemId = SubsystemId::new("hg_audio_engine");

/// Modular `hg-resource::ResourceImporter` decoding validated RIFF/WAV bytes into
/// `Arc<AudioBuffer>` payloads stored inside the HG Resource Engine cache.
pub struct WavResourceImporter {
    kind: ResourceKind,
}

impl WavResourceImporter {
    /// Creates a WAV importer bound to `kind` (typically [`ResourceKind::AudioClip`] or
    /// [`ResourceKind::SoundEffect`]).
    pub const fn new(kind: ResourceKind) -> Self {
        Self { kind }
    }
}

impl ResourceImporter for WavResourceImporter {
    fn kind(&self) -> ResourceKind {
        self.kind
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["wav"]
    }

    fn import(&self, asset_id: AssetId, raw_bytes: &[u8]) -> ResourceResult<DecodedPayload> {
        let buf = decode_wav(raw_bytes).map_err(|e| ResourceError::DecodeFailed {
            asset_id,
            message: e.to_string(),
        })?;
        let cpu_bytes = buf.cpu_bytes();
        Ok(DecodedPayload {
            data: Box::new(Arc::new(buf)),
            type_name: std::any::type_name::<Arc<AudioBuffer>>(),
            cpu_bytes,
            content_hash: content_sha256_hex(raw_bytes),
            format_version: 1,
        })
    }
}

struct AudioPerfGauges {
    active_voices: Gauge,
    queued_commands: Gauge,
    underrun_count: Gauge,
    last_callback_us: Gauge,
    last_mixer_us: Gauge,
}

/// Managed `hg-core::Subsystem` owning the game-thread side of the HG Audio Engine.
///
/// Notice the `!Send` audio backend (when using real OS audio like `cpal`) is managed via an
/// owner-thread `Box<dyn AudioBackend>` slot; in headless `hg-core::Engine` hosts,
/// [`NullAudioBackend`] satisfies `Send + 'static`.
pub struct AudioEngineSubsystem {
    config: AudioConfig,
    state: AudioLifecycleState,
    backend: Box<dyn AudioBackend + Send>,
    queues: GameQueueEnd,
    voices: VoiceAllocator,
    events_scratch: Vec<AudioEvent>,
    perf_gauges: Option<AudioPerfGauges>,
}

impl AudioEngineSubsystem {
    /// Creates a subsystem paired with its [`AudioQueueEnd`] for [`crate::mixer::AudioMixer`].
    pub fn new(
        config: AudioConfig,
        backend: Box<dyn AudioBackend + Send>,
    ) -> AudioResult<(Self, AudioQueueEnd)> {
        let cfg = config.validate()?;
        let (game_q, audio_q) = crate::queue::create_audio_queues(
            cfg.command_queue_capacity,
            cfg.event_queue_capacity,
            cfg.reclaim_queue_capacity,
        );
        let sub = Self {
            config: cfg,
            state: AudioLifecycleState::Uninitialized,
            backend,
            queues: game_q,
            voices: VoiceAllocator::new(cfg.max_voices),
            events_scratch: Vec::with_capacity(64),
            perf_gauges: None,
        };
        Ok((sub, audio_q))
    }

    /// Creates a default headless subsystem backed by [`NullAudioBackend`].
    pub fn headless(config: AudioConfig) -> AudioResult<(Self, AudioQueueEnd)> {
        Self::new(config, Box::new(NullAudioBackend::new()))
    }

    /// Current lifecycle state.
    pub const fn lifecycle_state(&self) -> AudioLifecycleState {
        self.state
    }

    /// Plays a decoded `Arc<AudioBuffer>` on `bus`, returning its generational [`VoiceHandle`].
    #[allow(clippy::too_many_arguments)]
    pub fn play(
        &mut self,
        buffer: Arc<AudioBuffer>,
        bus: BusId,
        gain: f32,
        pan: f32,
        pitch: f32,
        looping: bool,
        spatial: Option<SpatialParams>,
    ) -> AudioResult<VoiceHandle> {
        let handle = self
            .voices
            .allocate()
            .ok_or(AudioError::NoFreeVoice(self.config.max_voices))?;
        if let Err(err) = self.queues.try_send(AudioCommand::Play {
            handle,
            buffer,
            bus,
            gain,
            pan,
            pitch,
            looping,
            spatial,
        }) {
            self.voices.release(handle);
            return Err(err);
        }
        Ok(handle)
    }

    /// Sends a stop command for `handle`.
    pub fn stop(&mut self, handle: VoiceHandle) -> AudioResult<()> {
        self.queues.try_send(AudioCommand::Stop(handle))
    }

    /// Sends an urgent atomic stop-all signal that cannot be lost even when the queue is full.
    pub fn urgent_stop_all(&mut self) {
        self.queues
            .flags
            .urgent_stop_all
            .store(true, Ordering::Release);
        self.voices.clear_all();
    }

    /// Updates listener state for 3D spatialization.
    pub fn set_listener(&mut self, listener: ListenerState) -> AudioResult<()> {
        self.queues.try_send(AudioCommand::SetListener(listener))
    }

    /// Updates a mixer bus linear gain.
    pub fn set_bus_gain(&mut self, bus: BusId, gain: f32) -> AudioResult<()> {
        self.queues.try_send(AudioCommand::SetBusGain { bus, gain })
    }

    /// Updates a mixer bus mute state.
    pub fn set_bus_mute(&mut self, bus: BusId, muted: bool) -> AudioResult<()> {
        self.queues
            .try_send(AudioCommand::SetBusMute { bus, muted })
    }

    /// Triggers a linear fade on a mixer bus.
    pub fn start_bus_fade(
        &mut self,
        bus: BusId,
        target_gain: f32,
        duration_secs: f32,
    ) -> AudioResult<()> {
        self.queues.try_send(AudioCommand::StartBusFade {
            bus,
            target_gain,
            duration_secs,
        })
    }

    /// Drains finished-voice events, reclaims `Arc<AudioBuffer>` handles off the audio thread,
    /// and attempts owner-thread device recovery when disconnect flag is raised.
    pub fn pump(&mut self) -> Vec<AudioEvent> {
        self.events_scratch.clear();
        self.queues.drain_events(&mut self.events_scratch);
        for &ev in &self.events_scratch {
            if let AudioEvent::VoiceFinished(h) | AudioEvent::VoiceStopped(h) = ev {
                self.voices.release(h);
            }
        }
        let _ = self.queues.reclaim_buffers();

        if self
            .queues
            .flags
            .device_disconnected
            .load(Ordering::Acquire)
        {
            self.state = AudioLifecycleState::Recovering;
            if self
                .backend
                .recover(self.config.format, Arc::clone(&self.queues.flags))
                .is_ok()
            {
                self.state = AudioLifecycleState::Running;
            }
        }
        self.events_scratch.clone()
    }

    /// Returns a serializable [`AudioDiagnosticsSnapshot`].
    pub fn diagnostics_snapshot(&self) -> AudioDiagnosticsSnapshot {
        let f = &self.queues.flags;
        AudioDiagnosticsSnapshot {
            state: self.state,
            backend: self.backend.name().to_owned(),
            device_status: self.backend.status(),
            format: self.config.format,
            buffer_frames: self.config.buffer_frames,
            active_voices: f.active_voices.load(Ordering::Relaxed),
            reserved_voices: self.voices.occupied_count(),
            queued_commands: self.queues.queued_commands(),
            command_queue_capacity: self.queues.cmd_capacity,
            dropped_commands: f.dropped_commands.load(Ordering::Relaxed),
            dropped_events: f.dropped_events.load(Ordering::Relaxed),
            underrun_count: f.underrun_count.load(Ordering::Relaxed),
            last_callback_us: f.last_callback_us.load(Ordering::Relaxed),
            last_mixer_us: f.last_mixer_us.load(Ordering::Relaxed),
        }
    }

    fn sync_gauges(&mut self, ctx: &mut SubsystemContext<'_>) {
        if self.perf_gauges.is_none() {
            if let Some(diag) = ctx.diagnostics.as_deref() {
                let reg = diag.registry();
                self.perf_gauges = Some(AudioPerfGauges {
                    active_voices: reg.gauge("hg.audio.active_voices", &[]),
                    queued_commands: reg.gauge("hg.audio.queued_commands", &[]),
                    underrun_count: reg.gauge("hg.audio.underrun_count", &[]),
                    last_callback_us: reg.gauge_with_unit("hg.audio.last_callback_us", &[], "us"),
                    last_mixer_us: reg.gauge_with_unit("hg.audio.last_mixer_us", &[], "us"),
                });
            }
        }
        if let Some(g) = self.perf_gauges.as_ref() {
            let snap = self.diagnostics_snapshot();
            g.active_voices.set(snap.active_voices as f64);
            g.queued_commands.set(snap.queued_commands as f64);
            g.underrun_count.set(snap.underrun_count as f64);
            g.last_callback_us.set(snap.last_callback_us as f64);
            g.last_mixer_us.set(snap.last_mixer_us as f64);
        }
    }
}

impl Subsystem for AudioEngineSubsystem {
    fn descriptor(&self) -> SubsystemDescriptor {
        SubsystemDescriptor {
            id: AUDIO_ENGINE_SUBSYSTEM_ID,
            dependencies: &[],
            update_priority: 25,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn init(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.state = AudioLifecycleState::Initializing;
        self.backend
            .open_default(self.config.format, Arc::clone(&self.queues.flags))
            .map_err(|e| EngineError::Failed {
                message: e.to_string(),
            })?;
        self.state = AudioLifecycleState::Ready;
        self.sync_gauges(ctx);
        Ok(())
    }

    fn start(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.queues
            .flags
            .urgent_pause
            .store(false, Ordering::Release);
        self.state = AudioLifecycleState::Running;
        Ok(())
    }

    fn fixed_update(&mut self, ctx: &mut SubsystemContext<'_>, _dt: Duration) -> EngineResult<()> {
        let _ = self.pump();
        self.sync_gauges(ctx);
        Ok(())
    }

    fn pause(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.queues
            .flags
            .urgent_pause
            .store(true, Ordering::Release);
        self.state = AudioLifecycleState::Paused;
        Ok(())
    }

    fn resume(&mut self, _ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.queues
            .flags
            .urgent_pause
            .store(false, Ordering::Release);
        self.state = AudioLifecycleState::Running;
        Ok(())
    }

    fn shutdown(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.state = AudioLifecycleState::ShuttingDown;
        self.queues
            .flags
            .urgent_shutdown
            .store(true, Ordering::Release);
        self.backend.close();
        let _ = self.queues.reclaim_buffers();
        self.voices.clear_all();
        self.state = AudioLifecycleState::Stopped;
        self.sync_gauges(ctx);
        Ok(())
    }
}

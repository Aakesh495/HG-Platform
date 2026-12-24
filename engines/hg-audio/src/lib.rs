//! # `hg-audio` — HG Audio Engine
//!
//! Real-time-safe, `LGPL-3.0-or-later`, `#![forbid(unsafe_code)]` audio engine for the HG Platform
//! providing:
//! - Bounded wait-free SPSC command/event/reclaim queues (`rtrb`) + atomic urgent stop/shutdown.
//! - Backend-agnostic [`AudioBackend`] with headless [`NullAudioBackend`] and feature-gated
//!   `cpal` WASAPI/CoreAudio/ALSA output (`--features cpal-backend`).
//! - Validated pure-Rust RIFF/WAV PCM16/Float32 decoder + `hg-resource::ResourceImporter`.
//! - 5-bus real-time mixer (`Master`, `Music`, `Sfx`, `Ambient`, `Ui`) with soft-clip limiter.
//! - 2D and 3D spatial audio (inverse/linear/exponential attenuation, panning, Doppler, occlusion port).
//! - Pre-allocated DSP effects (`BiquadFilter` LPF/HPF, `FeedbackDelay`, `SimpleReverb`) with denormal flush.
//! - Bounded streaming PCM ring buffer integrating with `hg-resource::ConfinedAssetRoot::open_stream`.
//! - [`AudioEngineSubsystem`] integrating cleanly with `hg-core` and `hg-performance`.
//!
//! ## Licensing Boundary
//! Licensed under `LGPL-3.0-or-later`. MIT-licensed launcher crates (`apps/hg-launcher`,
//! `crates/*`, `runtimes/hg-native-client`) must never depend on `hg-audio`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod config;
pub mod device;
pub mod diagnostics;
pub mod dsp;
pub mod error;
pub mod integration;
pub mod mixer;
pub mod pcm;
pub mod queue;
pub mod spatial;
pub mod streaming;
pub mod voice;

pub use config::{
    flush_denormal, AudioConfig, AudioFormat, AudioLifecycleState, BusId, DEFAULT_BUFFER_FRAMES,
    DEFAULT_CHANNELS, DEFAULT_COMMAND_QUEUE_CAPACITY, DEFAULT_EVENT_QUEUE_CAPACITY,
    DEFAULT_MAX_VOICES, DEFAULT_RECLAIM_QUEUE_CAPACITY, DEFAULT_SAMPLE_RATE, MAX_SAMPLE_RATE,
    MIN_SAMPLE_RATE,
};
#[cfg(feature = "cpal-backend")]
pub use device::cpal_backend::CpalAudioBackend;
pub use device::{AudioBackend, AudioDeviceInfo, DeviceStatus, NullAudioBackend};
pub use diagnostics::AudioDiagnosticsSnapshot;
pub use dsp::{soft_clip, AudioEffect, BiquadFilter, FeedbackDelay, FilterMode, SimpleReverb};
pub use error::{AudioError, AudioResult};
pub use integration::{AudioEngineSubsystem, WavResourceImporter, AUDIO_ENGINE_SUBSYSTEM_ID};
pub use mixer::{AudioMixer, BusState};
pub use pcm::{decode_wav, encode_wav_pcm16, AudioBuffer, MAX_DECODED_SAMPLES};
pub use queue::{
    create_audio_queues, AudioCommand, AudioEvent, AudioQueueEnd, AudioSharedFlags, GameQueueEnd,
};
pub use spatial::{
    compute_spatial_mix, AttenuationModel, ListenerState, OcclusionProvider, SpatialMixResult,
    SpatialParams, SPEED_OF_SOUND,
};
pub use streaming::{
    create_stream_ring, AudioStreamConsumer, AudioStreamProducer, DEFAULT_STREAM_RING_SAMPLES,
};
pub use voice::{VoiceAllocator, VoiceHandle, VoiceSlot, VoiceState};

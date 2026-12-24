# HG Audio Engine — Architecture

`engines/hg-audio` (`LGPL-3.0-or-later`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`) implements a real-time-safe audio runtime for the HG Platform.

## Format Conventions

- **Output format default:** `48_000 Hz`, stereo (`2` channels), interleaved `f32`.
- **Buffer size default:** `512` frames (`~10.67 ms` deadline at `48 kHz`).
- **Voice pool default:** `64` pre-allocated voices.
- **Coordinate convention:** Right-handed Y-up (`m`, `m/s`), matching `hg-physics` and `hg-entity`.

## Dependency Graph

```text
hg-performance (LGPL-3.0-or-later)
        ▲
hg-core (LGPL-3.0-or-later)
        ▲
hg-resource (LGPL-3.0-or-later)
        ▲
hg-audio (LGPL-3.0-or-later)   [deps: hg-core, hg-performance, hg-resource, rtrb, serde, thiserror, optional cpal]
        ▲
hg-native-bin (LGPL-3.0-or-later)
```

## Module Map

| Module | Responsibility |
|---|---|
| `error.rs` | `AudioResult<T>`, structured `AudioError` |
| `config.rs` | `AudioConfig`, `AudioFormat`, `AudioLifecycleState`, `BusId`, `flush_denormal` |
| `queue.rs` | `rtrb` SPSC command/event/reclaim rings + atomic urgent flags (`AudioSharedFlags`) |
| `pcm.rs` | `AudioBuffer`, `decode_wav` (PCM16/Float32, header & NaN guards), `encode_wav_pcm16` |
| `device.rs` | `AudioBackend`, `NullAudioBackend`, feature-gated `CpalAudioBackend`, `DeviceStatus` |
| `voice.rs` | Generational `VoiceHandle`, `VoiceSlot`, `VoiceState`, `VoiceAllocator` |
| `mixer.rs` | 5-bus real-time `AudioMixer` (zero callback allocations) |
| `spatial.rs` | `ListenerState`, `SpatialParams`, `AttenuationModel`, `compute_spatial_mix`, `OcclusionProvider` |
| `dsp.rs` | `AudioEffect`, `BiquadFilter` (LPF/HPF), `FeedbackDelay`, `SimpleReverb`, `soft_clip` |
| `streaming.rs` | Bounded `rtrb` streaming PCM ring (`AudioStreamProducer`/`AudioStreamConsumer`) |
| `diagnostics.rs` | `AudioDiagnosticsSnapshot` |
| `integration.rs` | `WavResourceImporter` (`hg_resource::ResourceImporter`), `AudioEngineSubsystem` |

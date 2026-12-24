# Phase 8 — HG Audio Engine: Progress Log

- **Branch:** `phase-8/hg-audio-engine` (branched from `phase-7/hg-resource-engine` commit `a06d1e16f62e3dffc17faebfaea6d0141cf1bd0e`)
- **Docs Path:** `docs/architecture/phase-8/`
- **Approved Dependencies:** `rtrb = "0.3"` (`MIT OR Apache-2.0`, wait-free SPSC queues) and optional `cpal = { version = "0.18", optional = true }` (`Apache-2.0`, behind `--features cpal-backend`).

## Subphase Status

| Subphase | Scope | Status | Evidence |
|---|---|---|---|
| **8.0** | Architecture & design | Complete | Cohesive `engines/hg-audio` crate (`LGPL-3.0-or-later`, `#![forbid(unsafe_code)]`) |
| **8.1** | Audio Core | Complete | `config.rs`, `error.rs`, `pcm.rs` — validated config, lifecycle, RIFF/WAV PCM16/Float32 |
| **8.2** | Device Management | Complete | `device.rs` — `AudioBackend`, `NullAudioBackend`, feature-gated `CpalAudioBackend`, disconnect recovery |
| **8.3** | Playback & Voice Pool | Complete | `voice.rs`, `queue.rs` — generational `VoiceHandle`, fixed `VoicePool`, urgent atomic stop/shutdown |
| **8.4** | Audio Mixer | Complete | `mixer.rs` — 5 buses (`Master`, `Music`, `Sfx`, `Ambient`, `Ui`), gain/mute/pan/fades, soft-clip limiter |
| **8.5** | 3D Spatial Audio | Complete | `spatial.rs` — listener, inverse/linear/exponential attenuation, panning, Doppler, `OcclusionProvider` port |
| **8.6** | DSP & Effects | Complete | `dsp.rs` — `BiquadFilter` (LPF/HPF), `FeedbackDelay`, `SimpleReverb`, denormal flush (`1e-20`) |
| **8.7** | Streaming & Resource Integration | Complete | `streaming.rs` + `hg-resource::ConfinedAssetRoot::open_stream` + `WavResourceImporter` |
| **8.8** | Host / Core / Physics Integration | Complete | `integration.rs` + `runtimes/hg-native-bin/src/main.rs` (`worker_count: Some(2)`) + BVH occlusion test |
| **8.9** | Benchmarks & Validation | Complete | `audio_bench.rs` (`0.154 ms/block` for 64 spatial voices + LPF + Reverb), `226 passed; 0 failed; 10 ignored` |
| **8.10** | Docs, commit & CI | In progress | 13 docs in `docs/architecture/phase-8/`, commit & push to `origin/phase-8/hg-audio-engine` |

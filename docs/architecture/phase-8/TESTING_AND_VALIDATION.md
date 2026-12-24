# Testing and Validation

## `hg-audio` Automated Test Suite (No Speakers Required)

File: [`engines/hg-audio/tests/audio_engine_tests.rs`](../../../engines/hg-audio/tests/audio_engine_tests.rs) (5 integration tests, 0 failed, 0 ignored):

1. `config_and_wav_decoder_validate_untrusted_inputs` — invalid buffer size rejected, short/invalid WAV rejected, `encode_wav_pcm16` → `decode_wav` round-trip verified finite.
2. `playback_mixer_buses_fades_soft_clip_reclaim_and_urgent_stop` — loud sine soft-clipped within `[-1.0, 1.0]`, `VoiceFinished` event emitted, `reclaim_buffers()` drops off audio thread, full queue returns `QueueFull` + increments `dropped_commands`, `urgent_stop_all` silences output even when queue is full.
3. `spatial_audio_attenuation_pan_doppler_and_physics_occlusion` — inverse attenuation, right-channel panning, Doppler pitch up/down, and live `OcclusionProvider` backed by BVH-accelerated `hg_physics::PhysicsWorld::raycast`.
4. `dsp_effects_are_stable_and_streaming_enforces_backpressure_and_eof` — invalid filter cutoff rejected, `NaN` sanitized through `BiquadFilter`/`FeedbackDelay`/`SimpleReverb`, bounded stream ring backpressure, read, and cancellation.
5. `device_recovery_and_hg_core_resource_integration` — `NullAudioBackend` enumeration, disconnect, recovery; `WavResourceImporter` inside `hg_resource::ResourceRegistry`; `AudioEngineSubsystem` mounted in `hg_core::Engine` with JSON diagnostics round-trip and `hg.audio.*` gauges.

## Full Workspace Validation (Single Run)

| Check | Command | Result |
|---|---|---|
| Formatting | `cargo fmt --all -- --check` | PASS |
| Clippy | `cargo clippy --workspace --all-targets -- -D warnings` | PASS (zero warnings in `hg-audio`) |
| Workspace tests | `cargo test --workspace --no-fail-fast` | PASS — **226 passed; 0 failed; 10 ignored** across 55 suites |
| Documentation | `cargo doc -p hg-core -p hg-entity -p hg-physics -p hg-graphics -p hg-world -p hg-resource -p hg-audio --no-deps` | PASS (0 warnings) |
| Release build | `cargo build --workspace --release` | PASS |

## Safety, Licensing & Boundary Verification

- **`unsafe` audit (`engines/hg-audio/src/*.rs`):** `0` `unsafe` blocks (`#![forbid(unsafe_code)]`).
- **License:** `hg-audio` is `LGPL-3.0-or-later`; `rtrb 0.3.6` is `MIT OR Apache-2.0`; optional `cpal 0.18.2` is `Apache-2.0`.
- **MIT/LGPL boundary:** `0` LGPL matches in `hg-launcher` and `hg-native-client` (`cargo tree -e normal`).
- **Hardware-dependent note:** Live `cpal` WASAPI speaker playback is feature-gated behind `--features cpal-backend` and not exercised on headless CI runners.

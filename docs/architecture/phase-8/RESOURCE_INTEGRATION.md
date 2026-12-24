# Resource & Engine Integration

Sources:
- [`engines/hg-audio/src/integration.rs`](../../../engines/hg-audio/src/integration.rs)
- [`runtimes/hg-native-bin/src/main.rs`](../../../runtimes/hg-native-bin/src/main.rs)

- **Separation of duties:** `hg-resource` owns asset identity, confined loading, caching, and lifetime; `hg-audio` owns WAV decoding (`WavResourceImporter`), playback, mixing, DSP, spatialization, and device output.
- **`WavResourceImporter`** implements `hg_resource::ResourceImporter` for `ResourceKind::SoundEffect` / `ResourceKind::AudioClip`, decoding validated RIFF/WAV bytes into cached `Arc<AudioBuffer>` payloads.
- **`AudioEngineSubsystem`** (`AUDIO_ENGINE_SUBSYSTEM_ID = "hg_audio_engine"`, `update_priority: 25`) mounts inside `hg_core::Engine` and registers lock-free `hg.audio.*` gauges (`active_voices`, `queued_commands`, `underrun_count`, `last_callback_us`, `last_mixer_us`).
- **`hg-native-bin` host wiring:** Mounts `AudioEngineSubsystem` alongside Resource, Physics, World, Entity, Graphics, ChunkStore, and SimdCompute; raises `worker_count` from `Some(1)` to `Some(2)` so background streaming and asset loads do not serialize on a single worker.

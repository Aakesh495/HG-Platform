# Audio Streaming

Sources:
- [`engines/hg-audio/src/streaming.rs`](../../../engines/hg-audio/src/streaming.rs)
- [`engines/hg-resource/src/security.rs`](../../../engines/hg-resource/src/security.rs) (`open_stream`)

- Bounded lock-free `rtrb` sample ring (`DEFAULT_STREAM_RING_SAMPLES = 16_384` `f32` samples = `64 KiB` per active stream).
- `AudioStreamProducer::refill_pcm16(reader)` runs on a background worker (`hg_core::WorkerPool`), returns `Ok(0)` when full (explicit backpressure), detects EOF, and respects cooperative `cancel()`.
- `AudioStreamConsumer::read_samples(out)` never blocks or allocates, sanitizes non-finite values to `0.0`, pads trailing samples with silence, and reports `underrun = true` only when starved before EOF/cancellation.
- `hg-resource::ConfinedAssetRoot::open_stream(logical_path)` provides a symlink/traversal-checked `std::fs::File` handle so long music tracks never load completely into memory.

# Audio Playback & Voice Pool

Source: [`engines/hg-audio/src/voice.rs`](../../../engines/hg-audio/src/voice.rs)

- **Fixed pre-allocated pool:** Default `64` voices (`AudioConfig::max_voices` bounded `1..=512`).
- **Generational handles (`VoiceHandle { slot, generation }`):** Bumped on release so stale commands targeting finished/reused slots are safely ignored.
- **Supported controls:** `Play`, `Pause`, `Resume`, `Stop`, `SetVoiceGain`, `SetVoicePan`, `SetVoiceSpatial`, looping, fractional-playhead pitch/speed control (linear sample interpolation), and `urgent_stop_all()`.
- **Completion events:** Non-looping voices emit `AudioEvent::VoiceFinished(handle)` into the SPSC event ring; explicit stops emit `AudioEvent::VoiceStopped(handle)`.
- **Deferred reclamation:** Released `Arc<AudioBuffer>` references are returned over the SPSC reclaim ring so heap deallocation executes on the game thread inside `pump()`.

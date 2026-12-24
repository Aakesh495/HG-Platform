# Audio Device Management

Source: [`engines/hg-audio/src/device.rs`](../../../engines/hg-audio/src/device.rs)

## `AudioBackend` Abstraction

- `NullAudioBackend` (default): deterministic headless backend for speaker-free CI and tests, supporting simulated disconnect and open-failure injection (`set_fail_next_open`).
- `CpalAudioBackend` (`--features cpal-backend`, `cpal 0.18.2`, `Apache-2.0`): enumerates OS output devices (Windows WASAPI, macOS CoreAudio, Linux ALSA) and opens the default output stream.

## `!Send` Disconnect & Recovery Pattern

Because `cpal::Stream` is `!Send` on Windows WASAPI:
1. The OS stream error callback only executes `err_flags.device_disconnected.store(true, Ordering::Release)` — no locking, allocation, or stream destruction on the error thread.
2. On the owner/game thread, `AudioEngineSubsystem::pump()` checks `device_disconnected`, transitions state to `AudioLifecycleState::Recovering`, drops the invalidated stream, and calls `backend.recover(...)` to rebuild a new output stream cleanly.
3. Hardware-dependent live WASAPI speaker playback is intentionally kept feature-gated behind `cpal-backend` so headless CI runs deterministically.

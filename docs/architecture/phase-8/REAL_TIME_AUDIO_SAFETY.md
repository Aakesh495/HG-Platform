# Real-Time Audio Safety

Source: [`engines/hg-audio/src/queue.rs`](../../../engines/hg-audio/src/queue.rs)

## Callback Contract

`AudioMixer::render_callback` avoids:
- Heap allocation (`Vec::push`, `Box`, `String`, `format!`).
- Blocking locks (`Mutex`, `RwLock`, `hg_core::EventBus`).
- Filesystem/network I/O and synchronous decoding.
- Blocking logging.
- Unbounded loops or queues.
- Dropping `Arc<AudioBuffer>` on the audio thread.

## Queue Topology (`rtrb` 0.3.6, Wait-Free SPSC)

| Channel | Direction | Default Capacity | Overflow Behavior |
|---|---|---|---|
| Command ring | Game → Audio | `1024` | Returns `Err(AudioError::QueueFull)` + increments `dropped_commands` |
| Event ring | Audio → Game | `512` | Increments `dropped_events` (non-blocking) |
| Reclaim ring | Audio → Game | `256` | Defers `Arc<AudioBuffer>` drop to game thread inside `pump()` |

## Critical Command Priority

`AudioSharedFlags` exposes atomic booleans checked **before** draining the command ring every callback:
- `urgent_shutdown` → silences output and stops all voices immediately.
- `urgent_stop_all` → stops all voices atomically even when the command ring is completely full (verified by test).
- `urgent_pause` → outputs silence while preserving voice state.
- `device_disconnected` → signals owner thread to rebuild `!Send` stream cleanly.

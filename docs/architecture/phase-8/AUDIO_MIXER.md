# Audio Mixer

Source: [`engines/hg-audio/src/mixer.rs`](../../../engines/hg-audio/src/mixer.rs)

- **Built-in buses (`BusId`):** `Master`, `Music`, `Sfx`, `Ambient`, `Ui` (pre-allocated scratch buffers sized `buffer_frames * 2`).
- **Controls:** Per-bus linear gain, mute, linear fade (`StartBusFade`), equal-power stereo pan (`cos`/`sin` mapping from `[-1.0, 1.0]`), and per-bus `AudioEffect` slot.
- **Headroom & clipping protection:** Sub-buses sum into `Master`, scaled by `headroom_gain` (default `0.9`), then passed through `soft_clip(x) = x.tanh()` (returning `0.0` for non-finite inputs) guaranteeing output strictly in `[-1.0, 1.0]`.
- **Callback discipline:** Zero heap allocations, zero blocking locks, zero I/O, zero logging inside `AudioMixer::render_callback`.

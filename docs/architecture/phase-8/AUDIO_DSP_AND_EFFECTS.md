# Audio DSP and Effects

Source: [`engines/hg-audio/src/dsp.rs`](../../../engines/hg-audio/src/dsp.rs)

All effects implement `AudioEffect: Send + 'static` (`process(&mut [f32])`, `reset()`) with pre-allocated state and zero callback allocations:

- **`BiquadFilter`:** Stereo RBJ direct-form II transposed `LowPass` and `HighPass`. Validates `cutoff_hz` in `[10.0, 0.49 * sample_rate]` and `Q` in `(0.05, 20.0]`. Non-finite inputs sanitized to `0.0`.
- **`FeedbackDelay`:** Pre-allocated stereo ring buffer (`1..=192_000` frames), `feedback` in `[0.0, 0.95]`, clamped internal state (`[-4.0, 4.0]`).
- **`SimpleReverb`:** Lightweight Schroeder topology using 4 parallel `FeedbackDelay` comb filters scaled to `sample_rate`.
- **`soft_clip`:** Smooth `tanh` soft-clipping limiter with NaN guard.
- **Denormal protection:** `flush_denormal(x)` zeroes feedback state values with `|x| < 1e-20` to avoid x86-64 denormal stalls on Ryzen APU hardware.

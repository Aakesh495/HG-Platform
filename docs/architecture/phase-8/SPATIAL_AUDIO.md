# Spatial Audio

Source: [`engines/hg-audio/src/spatial.rs`](../../../engines/hg-audio/src/spatial.rs)

- **Multiple-listener policy:** Single active `ListenerState { position, forward, up, velocity }` (right-handed Y-up, `m`, `m/s`).
- **Attenuation models (`AttenuationModel`):**
  - `Inverse` (**default**): `ref_d / (ref_d + rolloff * (dist - ref_d))`
  - `Linear`: `1.0 - rolloff * (dist - ref_d) / (max_d - ref_d)`
  - `Exponential`: `(dist / ref_d)^(-rolloff)`
- **Stereo panning:** Projection of normalized listener-to-source direction onto `listener.right()` (`forward × up`), clamped to `[-1.0, 1.0]`.
- **Doppler shift:** Physical radial velocity formula using `SPEED_OF_SOUND = 343.0 m/s`, clamped safely to `[0.5, 2.0]`.
- **Optional occlusion port (`OcclusionProvider`):** Returns linear gain multiplier `[0.0, 1.0]` computed on the game thread (tested in `audio_engine_tests.rs` using BVH-accelerated `hg_physics::PhysicsWorld::raycast` with zero runtime coupling to `hg-physics`).

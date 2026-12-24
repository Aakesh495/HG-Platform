# Authenticated IPC & Live Vertical Slice

Extended `crates/hg-ipc::IpcCommand` (all backward-compatible, authenticated via session token
and protected Windows Named Pipe DACL `D:P(A;;GA;;;<SID>)(A;;GA;;;SY)`):

- `CreateGameSession { scene_id }` — strict `[a-z0-9_-]`, `1..=64` bytes.
- `SubmitInput { player_id, sequence, move_x_milli, move_z_milli, jump, sprint, yaw_milli_rad, pitch_milli_rad }` — fixed-point milli-units eliminating wire `NaN`/`Inf`.
- `TriggerInteract { player_id }` — authoritative range-checked interaction against beacon entity.
- `StepSession { steps }` — bounded `1..=60` fixed simulation steps + live frame packet.
- `SaveSession { slot }` / `LoadSession { slot }` — strict `[a-zA-Z0-9_-]`, `1..=64` bytes.
- `GetSessionSnapshot` — redacted diagnostics across session, mods, scripting, and gameplay.
- `StopGameSession` — stops active session cleanly without exiting `hg-native.exe`.

Verified end-to-end against the real compiled `hg-native.exe` binary in
`runtimes/hg-native-bin/tests/vertical_slice_ipc_e2e.rs`.

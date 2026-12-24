# Host Orchestrator Architecture

`runtimes/hg-native-bin/src/host.rs` resolves the Phase 13 sibling-subsystem borrow gap by owning
the real engine instances directly inside one ownership domain:

- `WorldEngine` (`hg-world`)
- `PhysicsWorld` (`hg-physics`)
- `EntityWorld` (`hg-entity`)
- `ResourceRegistry` (`hg-resource`)
- `ModEngine` (`hg-mod-engine`, `allow_unsigned_local = false` default)
- `ScriptingEngine` (`hg-scripting-engine`, **sharing** `ModEngine::shared_wasm_engine()`)
- `GameplayEngine` (`hg-gameplay-engine`)
- `Box<dyn GraphicsBackend>` (`hg-graphics`, `HeadlessGraphicsBackend` default for CI)

## Lifecycle

`Created → Initializing → Ready → Running ⇄ Paused → Stopping → Stopped` (plus `Failed` with
cleanup rollback on initialization errors).

## Vertical Slice Flow

1. Initialize ground chunk (`WorldEngine`), ground/player/beacon colliders (`PhysicsWorld`),
   entities (`EntityWorld`), core scene resource (`ResourceRegistry`), gameplay rules/inventory
   (`GameplayEngine`), and graphics backend.
2. Accept validated fixed-point player inputs (`SubmitInput` → `PlayerInputCommand` →
   `PhysicsWorld::body_mut` velocity & jump impulse).
3. Step simulation (`PhysicsWorld::step_fixed` → sync `EntityTransform` → `GameplayEngine::tick(Some(&mut scripting))` → build live `FramePacket` → `GraphicsBackend::submit_frame`).
4. Execute validated range-checked beacon interaction (`TriggerInteract` → flip `beacon.activated` →
   atomic `items/beacon_shard` inventory reward).
5. Save/load `.hgsave` atomically with SHA-256 verification and corruption recovery.
6. Shut down cleanly releasing gameplay, scripts, mods (with `ResourceRegistry` cleanup), physics,
   entities, world, and graphics.

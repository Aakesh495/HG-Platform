# Known Limitations

1. **No live multiplayer replication loop:** `networking` provides validated command envelopes,
   packet framing (`HGGP`), authority checks, and reconciliation evaluation. Full entity/world
   replication over encrypted QUIC remains future work.
2. **Sibling subsystem borrow coordination:** `GameplayEngineSubsystem::fixed_update` executes
   with `scripting = None` because `hg-core::Subsystem` callbacks do not hold simultaneous
   `&mut` borrows to sibling subsystems. Hosts drive live scripting/physics bridging explicitly
   via `GameplayEngine::tick(Some(&mut scripting))` and `submit_player_input(..., Some(&mut pw))`.
3. **Cross-platform determinism not claimed:** Same-binary/same-target execution is deterministic
   (monotonic tick, topological sort, fixed `dt`, no wall-clock rule checks). Bitwise IEEE-754
   determinism across architectures/compilers is not claimed. Wall-clock timings in diagnostics
   are best-effort OS measurements.
4. **No game-specific mechanics:** Minecraft-specific blocks, crafting recipes, mobs, or UI are
   intentionally excluded from `hg-gameplay-engine`.
5. **Inherited Phase 9–11 limitations:** Deferred Ed25519 signing, cooperative `wasmi` fuel
   metering, timing side channels, logical memory estimates, and plain TCP/UDP transport limits
   remain documented in prior phase reports.

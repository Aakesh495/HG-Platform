# Mod Lifecycle

Implemented in `engines/hg-mod-engine/src/lifecycle/mod.rs` and orchestrated by `ModEngine`.

## State Machine

```text
Discovered → Validated → Resolved → Prepared → Loaded → Active → Unloading → Unloaded
                                        ↓          ↓         ↓
                                      Failed ←─────┴─────────┘
```

- Every transition is checked by `ModState::can_transition_to`; illegal transitions return `ModError::InvalidTransition`.
- `Failed` allows safe recovery to `Unloading`, `Unloaded`, or re-`Validated`.
- **Preparation rollback:** Config/runtime preparation failure marks the mod `Failed` without entering `Loaded` or `Active`.
- **Load rollback:** Asset registration failure unloads the runtime and rolls back any assets registered in the failing batch.
- **Activation rollback:** `hg_init` failure or unauthorized event subscription unloads the runtime and removes mod-owned assets.
- **Orderly shutdown:** `ModEngine::shutdown_all` unloads mods in **reverse** dependency load order, removing event subscriptions, owned resources, and runtime instances.
- **Bounded history:** Last `128` `ModLifecycleEvent` transitions are retained for redacted diagnostics.

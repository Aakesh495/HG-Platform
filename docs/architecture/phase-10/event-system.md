# Controlled Event System

Implemented in `engines/hg-mod-engine/src/events/mod.rs`.

- **Typed events (`ModEvent`):** `ModInitialized`, `GameInitialized`, `Tick`, `WorldLifecycle`, `EntityLifecycle`, `ResourceLifecycle`, `Custom`, `ModShutdown`.
- **Deterministic priority order:** Higher `priority` executes first; ties break by ascending `EventSubscriptionId`.
- **Bounded queue:** `event_queue_capacity` (default `256`); overflow returns `ModError::EventError`.
- **Recursion protection:** `max_event_recursion` (default `4`) prevents infinite recursive event loops.
- **Error isolation:** Errors/traps inside one subscriber are captured into `DispatchReport::errors` and never block unrelated subscribers.
- **Lock-free callback pattern:** `matching_subscriptions` clones the sorted subscriber snapshot before callbacks execute.
- **Cleanup:** `remove_owner` removes every subscription when a mod unloads or fails activation.

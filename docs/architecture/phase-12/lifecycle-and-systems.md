# Gameplay Lifecycle and System Registry

## Lifecycle State Machine

`Uninitialized → Initializing → Ready → Running ⇄ Paused → Stopping → Stopped` (plus `Failed` on
initialization error). Double shutdown is idempotent (`Stopped → Stopped`). Initialization failures
roll back any previously initialized systems in reverse dependency order.

## System Registry (`GameplaySystemRegistry`)

- Rejects duplicate `GameplaySystemId` registrations and missing dependencies.
- Uses Kahn topological sorting with `(priority, Reverse(id))` deterministic tie-breaking.
- Rejects dependency cycles with `GameplayError::SystemDependencyCycle`.
- Supports enable/disable without unregistering.
- Isolates runtime `tick` errors per system while preserving deterministic execution order.
- Calls `shutdown` in strict reverse execution order.

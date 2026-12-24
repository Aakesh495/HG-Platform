# Scripting Integration and Networking Boundaries

## Phase 11 Scripting Bridge (`GameplayScriptBridge`)

- Maps `GameplayEvent` values to `hg_scripting_engine::ScriptEvent`.
- Enforces bounded batch size (`max_script_events_per_tick`).
- Isolates trapping or failing script callbacks so gameplay validation and ticks continue cleanly.
- Scripts receive zero mutable references to internal gameplay structures and cannot bypass
  range, ownership, permission, or cooldown validation.

## Phase 9 Networking Boundary (`AuthoritativeCommandValidator`)

- Encodes validated `GameplayCommandEnvelope` messages inside `hg_networking::Packet`
  (`MessageType::Payload`, magic `HGGP`, capped at `64 KiB`).
- Enforces `AuthorityRole::ServerAuthoritative` (rejects client-side authority bypass),
  authenticated sender ownership, future-version rejection, and max state-version lag.
- Provides `evaluate_reconciliation` returning `Accepted`, `ReconcileRequired`, or `StaleIgnored`.
- Does **not** provide live internet multiplayer replication or alter Phase 9 plain TCP/UDP
  transport security limitations.

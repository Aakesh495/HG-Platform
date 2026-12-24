# Script Scheduler and Execution Budgets

## Queueing and Fairness

- Bounded multi-bucket queue (`Critical`, `High`, `Normal`, `Low`) enforcing `QueueFull` on overflow.
- Deterministic weighted round-robin slot schedule:
  `[Critical, High, Critical, Normal, High, Normal, Critical, Low]`.
- Falls back to the highest non-empty bucket when the preferred bucket is empty.
- Explicit cancellation by task handle (`cancel_task`) or script owner (`cancel_script_tasks`).

## Budget Enforcement and Failure Policies

- Every invocation receives a fuel budget clamped to both the script manifest and host
  `default_fuel_per_call`.
- Aggregate tick execution stops once `max_tasks_per_tick` or `max_fuel_per_tick` is reached.
- On fuel exhaustion or reaching `max_consecutive_failures`, `FailurePolicy` applies:
  - `Suspend` (default): transitions script to `Suspended` and cancels queued tasks.
  - `Cooldown`: skips script until `current_tick + cooldown_ticks`.
  - `Fail`: transitions script to terminal `Failed` and removes subscriptions/tasks.
  - `Isolate`: records failure while keeping unrelated scripts running.

## Deterministic vs. Best-Effort Guarantees

- **Deterministic:** queue ordering, cancellation, fuel limits, and failure policy transitions.
- **Best-effort:** wall-clock execution duration (`total_duration_us`, `last_duration_us`).

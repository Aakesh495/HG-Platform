# Script Lifecycle State Machine

Primary happy path:

`Discovered → Validated → Prepared → Loaded → Active ⇄ Suspended → Unloading → Unloaded`

Any preparation, load, activation, or fatal failure transitions explicitly to `Failed`.

## Allowed Transitions

| From | Allowed Next States |
| --- | --- |
| `Discovered` | `Validated`, `Failed`, `Unloaded` |
| `Validated` | `Prepared`, `Failed`, `Unloading`, `Unloaded` |
| `Prepared` | `Loaded`, `Failed`, `Unloading`, `Unloaded` |
| `Loaded` | `Active`, `Suspended`, `Unloading`, `Failed` |
| `Active` | `Suspended`, `Unloading`, `Failed` |
| `Suspended` | `Active`, `Unloading`, `Failed` |
| `Unloading` | `Unloaded`, `Failed` |
| `Unloaded` | `Validated`, `Prepared` |
| `Failed` | `Unloading`, `Unloaded`, `Validated` |

## Safety Guarantees

- Double initialization (`Active → Active`) is rejected with `ScriptError::InvalidTransition`.
- Failed `load` or `activate` rolls back the runtime and transitions cleanly to `Failed`.
- `unload_script` is idempotent when already `Unloaded`, cancels pending scheduler tasks, removes
  event subscriptions, flushes dirty storage, and drops guest linear memory.
- Failures remain isolated to the offending script.

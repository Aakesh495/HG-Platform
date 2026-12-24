# Events and Isolated Storage

## Event Integration (`ScriptEventBridge`)

Reuses `hg_mod_engine::ModEventDispatcher` directly instead of duplicating event bus logic:

- Maps `ScriptId` ownership via deterministic collision-resistant synthetic owner keys.
- Supports bounded queueing, deterministic priority sorting, recursion depth limits, authorized
  cancellation (`EventDisposition::Cancel`), unsubscribe, owner cleanup, and per-subscriber error
  isolation.

## Isolated Storage and Configuration (`ScriptStorage`)

- Confines each script to `<storage_root>/<script_id>` using `hg-mod-engine` path confinement and
  symlink/reparse-point checks.
- Strict key validation (`[a-zA-Z0-9_.-]`, `1..=64` bytes, no `..`, leading/trailing `.`).
- Rejects secret-like keys (`password`, `secret`, `api_key`, tokens, private keys).
- Enforces per-value (`16 KiB`) and total per-script byte quotas (`512 KiB` default).
- Cross-script reads and writes are rejected (`caller != target`).
- Atomic temp-write-then-rename updates for both `kv_store.json` and `config.json`.
- Supports versioned config migration (`ScriptConfigMigrator`) and corrupt-file backup
  (`*.json.corrupt`) with automatic recovery to schema defaults.

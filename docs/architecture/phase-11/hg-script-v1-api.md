# `hg_script_v1` Guest-Host ABI

Import module name: `hg_script_v1` (`SCRIPT_API_VERSION = "1.0.0"`, code `10000`).
Versioned independently from `hg-mod-engine`'s `hg_mod_v1` ABI.

## Host Imports (all bounded, non-blocking, capability-gated)

| Function | Signature | Required Capability | Behavior |
| --- | --- | --- | --- |
| `hg_script_api_version` | `() -> i32` | None | Returns `10000` (`1.0.0`). |
| `hg_script_get_tick` | `() -> i64` | `read_tick` | Returns simulation tick (traps if denied). |
| `hg_script_get_id` | `(ptr, cap) -> i32` | `read_identity` | Writes UTF-8 `ScriptId` into guest memory. |
| `hg_script_has_capability` | `(cap_id) -> i32` | None | Read-only check (`1` = granted, `0` = denied). |
| `hg_script_log` | `(level, ptr, len) -> i32` | `log` | Sanitizes & rate-limits UTF-8 log (`<= 512 B`). |
| `hg_script_config_get` | `(kptr, klen, optr, ocap) -> i32` | `read_config` | Reads validated config snapshot value. |
| `hg_script_storage_get` | `(kptr, klen, optr, ocap) -> i32` | `read_storage` | Reads script-owned KV value. |
| `hg_script_storage_set` | `(kptr, klen, vptr, vlen) -> i32` | `write_storage` | Validates key/secret/quota (`<= 16 KiB`), stages atomic write. |
| `hg_script_resource_exists` | `(kptr, klen) -> i32` | `lookup_resource` | Checks pre-approved resource set (`1` / `0`). |
| `hg_script_defer_task` | `(tptr, tlen, pptr, plen) -> i32` | `schedule_deferred_task` | Queues deferred request (`<= 8` per call, tag `<= 64 B`, payload `<= 1024 B`). |

### Status Codes

`OK = 0`, `NOT_FOUND = -1`, `PERMISSION_DENIED = -2`, `INVALID_INPUT = -3`,
`BUFFER_TOO_SMALL = -4`, `LIMIT_EXCEEDED = -5`.

## Optional Guest Exports

- `hg_script_init() -> i32` (non-zero return rolls back activation to `Failed`).
- `hg_script_on_tick(tick: i64) -> i32`
- `hg_script_on_event(event_code: i32) -> i32`
- `hg_script_on_deferred(tag_code: i32) -> i32`
- `hg_script_shutdown()` (traps isolated so unload always completes).

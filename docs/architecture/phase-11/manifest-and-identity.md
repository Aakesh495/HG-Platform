# Manifest Format and Identity

## Script Identity (`ScriptId`)

- Length: `2..=64` ASCII bytes.
- First character: `[a-z0-9]`; remaining characters: `[a-z0-9_.-]`.
- Rejects `..`, trailing `.`, and reserved HG prefixes (`hg`, `hg.`, `hg_`, `hg-`, `engine`,
  `engine.`, `core`, `core.`, `system`, `system.`, `internal`, `native`).

## Manifest Schema (`formatVersion = 1`)

Parsed strictly with `#[serde(rename_all = "camelCase", deny_unknown_fields)]` and capped at
`128 KiB`:

- `formatVersion`: must equal `1`.
- `id`: validated `ScriptId`.
- `version`: strict SemVer (`MAJOR.MINOR.PATCH[-pre][+build]`).
- `metadata`: `{ name, author, description, license? }` (control characters rejected).
- `runtime`: `"wasm"` (only supported backend in Phase 11).
- `entryModule`: relative path ending in `.wasm` (validated via `validate_relative_package_path`).
- `engineVersion`: SemVer requirement matched against host engine version (`0.11.0`).
- `scriptApiVersion`: SemVer requirement matched against `hg_script_v1` (`1.0.0`).
- `permissions`: explicit set of `ScriptCapability` tokens (deny-by-default).
- `eventSubscriptions`: up to `64` topic strings (`<= 64` bytes, no control chars).
- `resourceDependencies`: up to `128` logical keys (rejects `..`, `\`, `:`, control chars).
- `optionalDependencies`: up to `32` `{ id, version, reason? }` edges (no self-deps or duplicates).
- `executionLimits`: optional `{ maxFuelPerCall, maxMemoryBytes, maxTableElements, priority }`,
  always clamped against host policy ceilings.
- `configSchema`: optional `{ schemaVersion, defaults, allowedKeys }`; rejects `schemaVersion = 0`,
  unknown default keys, and secret-like key names (`password`, `secret`, `api_key`, tokens, keys).
- `hotReloadable`: boolean opt-in for controlled hot reload.

# Manifest Schema (`hgmod.json`, v1)

Implemented in `engines/hg-mod-engine/src/manifest/mod.rs` with `#[serde(rename_all = "camelCase", deny_unknown_fields)]`.

## Fields

| Field | Type | Validation |
|---|---|---|
| `formatVersion` | `u32` | Must equal `1` |
| `id` | `ModId` | `2..=64` ASCII `[a-z0-9_.-]`, starts with `[a-z0-9]`, no `..`, no trailing `.`, rejects reserved `hg`/`engine`/`core`/`system`/`internal`/`native` & prefixes |
| `version` | `ModVersion` | Strict SemVer (`MAJOR.MINOR.PATCH[-pre][+build]`) |
| `metadata` | `ModMetadata` | Non-empty `name`/`author`/`license` (`<= 128 B`), `description` (`<= 1024 B`) |
| `engineVersion` | `ModVersionReq` | Strict SemVer range (`1..=128 B`) |
| `modApiVersion` | `ModVersionReq` | Strict SemVer range (`1..=128 B`) |
| `runtime` | `"declarative" \| "wasm"` | Must match `entryPoints.wasmModule` presence |
| `dependencies` | `Vec<ModDependency>` | Max `64`; no self-dep or duplicates |
| `optionalDependencies` | `Vec<ModDependency>` | Max `64`; no self-dep or duplicates across required/optional |
| `conflicts` | `Vec<ModDependency>` | Max `64`; no self-conflict |
| `permissions` | `BTreeSet<ModCapability>` | Deny-by-default; checked against `ModEngineConfig::allowed_capabilities` |
| `assets` | `Vec<ModAssetDeclaration>` | Max `512`; validated relative paths; case-insensitive uniqueness |
| `entryPoints` | `ModEntryPoints` | `wasmModule` (`.wasm` required for `wasm`, forbidden for `declarative`), `eventSubscriptions` (`<= 64 B`, no control chars), `declarativeContent` |
| `configSchema` | `Option<ModConfigSchema>` | `schemaVersion >= 1`; defaults keys must exist in `allowedKeys` when non-empty |
| `integrity` | `BTreeMap<String, String>` | Max `512`; valid relative path -> 64-char hex SHA-256 |
| `hotReloadable` | `bool` | Defaults to `false` |
| `networkRequired` | `bool` | Defaults to `true` |

Max manifest JSON size: **`256 KiB`**.

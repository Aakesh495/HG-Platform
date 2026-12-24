# Resource Loading and Security

Sources:
- [`engines/hg-resource/src/security.rs`](../../../engines/hg-resource/src/security.rs)
- [`engines/hg-resource/src/registry.rs`](../../../engines/hg-resource/src/registry.rs)

## Confined Filesystem Loading (`ConfinedAssetRoot`)

All untrusted disk reads pass through `ConfinedAssetRoot`:
1. `new(root, max_file_bytes)` canonicalizes the root directory and requires `max_file_bytes > 0` (default `DEFAULT_MAX_FILE_BYTES = 64 MiB`).
2. `resolve_file(logical_path)` normalizes the logical key, calls `symlink_metadata` to forbid symbolic links inside the root, canonicalizes the target, enforces `starts_with(&canonical_root)`, and verifies `is_file()`.
3. `read_bounded(logical_path)` checks `metadata().len() <= max_file_bytes` and reads via `file.take(max_file_bytes + 1)` so files growing mid-read still fail with `ResourceError::FileTooLarge`.

## Loading & Decode Separation

- I/O (`ConfinedAssetRoot::read_bounded`) is separated from decoding (`ResourceImporter::import`) and registry commit (`ResourceRegistry::commit_decoded`).
- `find_importer(kind, ext)` prefers an exact lowercase extension match and falls back to a wildcard (`extensions() == &[]`) importer for that `ResourceKind`.
- If decoding or budget planning fails during a reload, the previously loaded valid resource remains intact and live.
- No resource content is ever executed as code.

## Diagnostics

`ResourceRegistry` records `last_load_us` (disk read), `last_decode_us` (importer decode), `total_loads`, and `failed_loads` without exposing private absolute paths in error strings.

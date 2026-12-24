# HG Mod Package Format (`.hgmod` v1)

A `.hgmod` v1 package is a standard DEFLATE/Stored ZIP archive (or an unpacked directory for local development) containing:

- `hgmod.json` (required) — strict UTF-8 JSON manifest (`formatVersion: 1`).
- Optional `bin/<name>.wasm` — WebAssembly binary entry point (required when `runtime = "wasm"`, forbidden when `runtime = "declarative"`).
- Optional declared asset files beneath normalized relative paths (registered under `mods/<mod_id>/<path>`).

## Package Digest

- **Archive packages (`.hgmod`):** SHA-256 of the raw compressed archive file.
- **Unpacked dev directories:** Deterministic SHA-256 over sorted `(normalized_path, file_sha256)` pairs (`compute_canonical_tree_digest`).

## Compatibility Rules

- `formatVersion` must equal `1` (`MOD_PACKAGE_FORMAT_VERSION`); unknown versions return `ModError::UnsupportedFormatVersion`.
- `engineVersion` and `modApiVersion` are evaluated as SemVer requirements against the host's advertised versions.
- Unsigned local packages are permitted only when `ModEngineConfig::allow_unsigned_local` is `true`; cryptographic package signing verification is **not** yet implemented inside `hg-mod-engine`.

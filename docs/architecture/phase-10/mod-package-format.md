# HG Mod Package Format (`.hgmod` v1)

A `.hgmod` v1 package is a standard DEFLATE/Stored ZIP archive (or an unpacked directory for local development) containing:

- `hgmod.json` (required) — strict UTF-8 JSON manifest (`formatVersion: 1`).
- Optional `bin/<name>.wasm` — WebAssembly binary entry point (required when `runtime = "wasm"`, forbidden when `runtime = "declarative"`).
- Optional declared asset files beneath normalized relative paths (registered under `mods/<mod_id>/<path>`).
- **No undeclared files:** Any file not listed in `hgmod.json` (`assets`, `entryPoints.wasmModule`, or `integrity`) is rejected by `verify_package_contents`.

## Package Digest & Integrity

- **Archive packages (`.hgmod`):** SHA-256 of the raw compressed archive file.
- **Unpacked dev directories:** Deterministic SHA-256 over sorted `(normalized_path, file_sha256)` pairs (`compute_canonical_tree_digest`).
- When `manifest.integrity` is non-empty, **every** non-manifest file in the package must have a matching SHA-256 entry.
- **Important:** SHA-256 integrity verification detects corruption or tampering against the manifest only. It does **not** authenticate the publisher or prove trustworthiness.

## Compatibility & Unsigned Package Policy (Phase 10.1)

- `formatVersion` must equal `1` (`MOD_PACKAGE_FORMAT_VERSION`); unknown versions return `ModError::UnsupportedFormatVersion`.
- `engineVersion` and `modApiVersion` are evaluated as SemVer requirements against the host's advertised versions.
- **Cryptographic package signing (Ed25519) is deferred / not yet implemented inside `hg-mod-engine`.**
- `ModEngineConfig::allow_unsigned_local` **defaults to `false` (fail-closed)**.
- When `allow_unsigned_local == false`, `ModPackage::from_archive`, `from_directory`, `from_parts`, `install_archive`, `ModEngine::register_package`, and `ModEngine::hot_reload` all reject unsigned packages with `ModError::UnsignedPackageRejected`.
- Callers must explicitly set `allow_unsigned_local: true` only for trusted local development packages.

# Per-Mod Configuration & Private Storage

Implemented in `engines/hg-mod-engine/src/storage/mod.rs`.

- Each mod receives an isolated canonicalized directory `<storage_root>/<mod_id>` checked against symlink/reparse escapes.
- Config envelope (`config.json`): `schemaVersion` + `values` (`deny_unknown_fields`, max `256 KiB`).
- Private data files bounded by `MAX_MOD_DATA_FILE_BYTES` (`1 MiB`).
- Atomic persistence via write-to-`.tmp` followed by `fs::rename`.
- Explicit migration callback (`ConfigMigrator`) upgrades older schema versions and backfills missing defaults; newer unknown schema versions fail closed.
- Corrupted/unreadable config files are backed up to `config.json.corrupt` and restored from defaults cleanly.
- Cross-mod config writes are rejected by `save_config_checked`.
- Keys resembling credentials/secrets (`password`, `secret`, `private_key`, `api_key`, `auth_token`, `access_token`, `refresh_token`) are rejected from ordinary mod configuration.

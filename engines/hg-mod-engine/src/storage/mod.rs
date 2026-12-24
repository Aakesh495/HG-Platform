//! Isolated per-mod private storage and versioned configuration persistence.
//!
//! Guarantees:
//! - Each mod receives its own canonicalized directory (`<storage_root>/<mod_id>`).
//! - Atomic write-temp-then-rename configuration updates.
//! - Schema version tracking, explicit migration callback, and corrupt-config backup/recovery.
//! - Cross-mod read/write isolation and bounded file sizes.
//! - Rejects obvious credential/secret keys from ordinary mod configuration.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::archive::{is_symlink_or_reparse_point, resolve_confined_path};
use crate::error::{ModError, ModResult};
use crate::identity::ModId;
use crate::manifest::ModConfigSchema;

/// Default hard ceiling for a single mod configuration file (`256 KiB`).
pub const MAX_MOD_CONFIG_BYTES: u64 = 256 * 1024;
/// Default hard ceiling for a single private mod data file (`1 MiB`).
pub const MAX_MOD_DATA_FILE_BYTES: u64 = 1024 * 1024;

/// Keys forbidden inside ordinary mod configuration to avoid accidental secret storage.
const FORBIDDEN_SECRET_KEYS: &[&str] = &[
    "password",
    "secret",
    "private_key",
    "privatekey",
    "api_key",
    "apikey",
    "auth_token",
    "authtoken",
    "access_token",
    "accesstoken",
    "refresh_token",
    "refreshtoken",
];

/// Versioned persisted configuration envelope for a single mod.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ModConfigFile {
    /// Configuration schema version.
    pub schema_version: u32,
    /// Validated configuration key-value entries.
    pub values: BTreeMap<String, serde_json::Value>,
}

/// Optional migration hook transforming an older config version to `target_version`.
pub type ConfigMigrator = dyn Fn(u32, BTreeMap<String, serde_json::Value>) -> ModResult<BTreeMap<String, serde_json::Value>>
    + Send
    + Sync;

/// Manages isolated per-mod directories beneath a canonical storage root.
#[derive(Debug, Clone)]
pub struct ModStorage {
    canonical_root: PathBuf,
    max_data_bytes: u64,
}

impl ModStorage {
    /// Opens or creates the root storage directory and canonicalizes it.
    pub fn new(root: &Path, max_data_bytes: u64) -> ModResult<Self> {
        fs::create_dir_all(root).map_err(|source| ModError::Io {
            context: "create mod storage root",
            path: root.to_path_buf(),
            source,
        })?;
        if is_symlink_or_reparse_point(root)? {
            return Err(ModError::UnsafePath(
                "mod storage root must not be a symlink or reparse point".to_owned(),
            ));
        }
        let canonical_root = fs::canonicalize(root).map_err(|source| ModError::Io {
            context: "canonicalize mod storage root",
            path: root.to_path_buf(),
            source,
        })?;
        Ok(Self {
            canonical_root,
            max_data_bytes: max_data_bytes.max(1024),
        })
    }

    fn mod_dir(&self, mod_id: &ModId) -> ModResult<PathBuf> {
        let dir = resolve_confined_path(&self.canonical_root, mod_id.as_str(), false)?;
        fs::create_dir_all(&dir).map_err(|source| ModError::Io {
            context: "create per-mod storage dir",
            path: dir.clone(),
            source,
        })?;
        if is_symlink_or_reparse_point(&dir)? {
            return Err(ModError::UnsafePath(format!(
                "per-mod storage directory for '{mod_id}' must not be a symlink/reparse point"
            )));
        }
        fs::canonicalize(&dir).map_err(|source| ModError::Io {
            context: "canonicalize per-mod storage dir",
            path: dir,
            source,
        })
    }

    /// Reads a private data file owned by `owner_mod` (cannot escape its directory).
    pub fn read_private_file(&self, owner_mod: &ModId, rel_path: &str) -> ModResult<Vec<u8>> {
        let dir = self.mod_dir(owner_mod)?;
        let target = resolve_confined_path(&dir, rel_path, true)?;
        let file = File::open(&target).map_err(|source| ModError::Io {
            context: "open private mod file",
            path: target.clone(),
            source,
        })?;
        let mut buf = Vec::new();
        file.take(self.max_data_bytes.saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|source| ModError::Io {
                context: "read private mod file",
                path: target,
                source,
            })?;
        if buf.len() as u64 > self.max_data_bytes {
            return Err(ModError::ArchiveSecurity(format!(
                "private data file exceeds limit {} bytes",
                self.max_data_bytes
            )));
        }
        Ok(buf)
    }

    /// Atomically writes a private data file owned by `owner_mod`.
    pub fn write_private_file(
        &self,
        owner_mod: &ModId,
        rel_path: &str,
        bytes: &[u8],
    ) -> ModResult<()> {
        if bytes.len() as u64 > self.max_data_bytes {
            return Err(ModError::ArchiveSecurity(format!(
                "private data write {} exceeds limit {} bytes",
                bytes.len(),
                self.max_data_bytes
            )));
        }
        let dir = self.mod_dir(owner_mod)?;
        let target = resolve_confined_path(&dir, rel_path, false)?;
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|source| ModError::Io {
                context: "create private mod subdir",
                path: parent.to_path_buf(),
                source,
            })?;
        }
        atomic_write_bytes(&target, bytes)
    }

    /// Loads or initializes versioned config for `mod_id` with schema validation, migration,
    /// and safe corrupt-file recovery (backs up corrupt file and restores defaults).
    ///
    /// Returns `(config, recovered_from_corruption)`.
    pub fn load_or_init_config(
        &self,
        mod_id: &ModId,
        schema: &ModConfigSchema,
        migrator: Option<&ConfigMigrator>,
    ) -> ModResult<(ModConfigFile, bool)> {
        let dir = self.mod_dir(mod_id)?;
        let cfg_path = resolve_confined_path(&dir, "config.json", false)?;
        validate_secret_free_keys(mod_id, &schema.defaults)?;

        if !cfg_path.exists() {
            let fresh = ModConfigFile {
                schema_version: schema.schema_version,
                values: schema.defaults.clone(),
            };
            self.save_config(mod_id, schema, &fresh)?;
            return Ok((fresh, false));
        }

        let raw = match File::open(&cfg_path).and_then(|f| {
            let mut buf = Vec::new();
            f.take(MAX_MOD_CONFIG_BYTES.saturating_add(1))
                .read_to_end(&mut buf)?;
            Ok(buf)
        }) {
            Ok(b) if b.len() as u64 <= MAX_MOD_CONFIG_BYTES => b,
            _ => return self.recover_corrupt_config(mod_id, &cfg_path, schema),
        };

        let parsed: ModConfigFile = match serde_json::from_slice(&raw) {
            Ok(p) => p,
            Err(_) => return self.recover_corrupt_config(mod_id, &cfg_path, schema),
        };

        if parsed.schema_version > schema.schema_version {
            return Err(ModError::ConfigError {
                mod_id: mod_id.clone(),
                message: format!(
                    "config schema version {} is newer than supported {}",
                    parsed.schema_version, schema.schema_version
                ),
            });
        }

        let mut values = if parsed.schema_version < schema.schema_version {
            let mig = migrator.ok_or_else(|| ModError::ConfigError {
                mod_id: mod_id.clone(),
                message: format!(
                    "cannot migrate config from v{} to v{} without migrator",
                    parsed.schema_version, schema.schema_version
                ),
            })?;
            mig(parsed.schema_version, parsed.values)?
        } else {
            parsed.values
        };

        // Backfill missing defaults while preserving existing valid keys.
        for (k, v) in &schema.defaults {
            values.entry(k.clone()).or_insert_with(|| v.clone());
        }

        let updated = ModConfigFile {
            schema_version: schema.schema_version,
            values,
        };
        validate_config_against_schema(mod_id, schema, &updated)?;
        if parsed.schema_version != schema.schema_version {
            self.save_config(mod_id, schema, &updated)?;
        }
        Ok((updated, false))
    }

    /// Validates and atomically persists `config` strictly inside `mod_id`'s private dir.
    pub fn save_config(
        &self,
        mod_id: &ModId,
        schema: &ModConfigSchema,
        config: &ModConfigFile,
    ) -> ModResult<()> {
        validate_config_against_schema(mod_id, schema, config)?;
        let dir = self.mod_dir(mod_id)?;
        let cfg_path = resolve_confined_path(&dir, "config.json", false)?;
        let encoded = serde_json::to_vec_pretty(config).map_err(|e| ModError::ConfigError {
            mod_id: mod_id.clone(),
            message: format!("failed to serialize config: {e}"),
        })?;
        if encoded.len() as u64 > MAX_MOD_CONFIG_BYTES {
            return Err(ModError::ConfigError {
                mod_id: mod_id.clone(),
                message: format!(
                    "serialized config {} exceeds limit {MAX_MOD_CONFIG_BYTES}",
                    encoded.len()
                ),
            });
        }
        atomic_write_bytes(&cfg_path, &encoded)
    }

    /// Rejects cross-mod config writes unless `caller == target`.
    pub fn save_config_checked(
        &self,
        caller: &ModId,
        target: &ModId,
        schema: &ModConfigSchema,
        config: &ModConfigFile,
    ) -> ModResult<()> {
        if caller != target {
            return Err(ModError::ConfigError {
                mod_id: caller.clone(),
                message: format!("cross-mod config write denied (target '{target}')"),
            });
        }
        self.save_config(target, schema, config)
    }

    fn recover_corrupt_config(
        &self,
        mod_id: &ModId,
        cfg_path: &Path,
        schema: &ModConfigSchema,
    ) -> ModResult<(ModConfigFile, bool)> {
        let backup = cfg_path.with_extension("json.corrupt");
        let _ = fs::rename(cfg_path, &backup);
        let fresh = ModConfigFile {
            schema_version: schema.schema_version,
            values: schema.defaults.clone(),
        };
        self.save_config(mod_id, schema, &fresh)?;
        Ok((fresh, true))
    }
}

fn validate_config_against_schema(
    mod_id: &ModId,
    schema: &ModConfigSchema,
    config: &ModConfigFile,
) -> ModResult<()> {
    if config.schema_version != schema.schema_version {
        return Err(ModError::ConfigError {
            mod_id: mod_id.clone(),
            message: format!(
                "schema mismatch (expected {}, got {})",
                schema.schema_version, config.schema_version
            ),
        });
    }
    validate_secret_free_keys(mod_id, &config.values)?;
    if !schema.allowed_keys.is_empty() {
        for key in config.values.keys() {
            if !schema.allowed_keys.contains(key) {
                return Err(ModError::ConfigError {
                    mod_id: mod_id.clone(),
                    message: format!("unknown config key '{key}' rejected by schema"),
                });
            }
        }
    }
    Ok(())
}

fn validate_secret_free_keys(
    mod_id: &ModId,
    values: &BTreeMap<String, serde_json::Value>,
) -> ModResult<()> {
    for key in values.keys() {
        let lower = key.to_ascii_lowercase();
        if FORBIDDEN_SECRET_KEYS.iter().any(|bad| lower.contains(bad)) {
            return Err(ModError::ConfigError {
                mod_id: mod_id.clone(),
                message: format!(
                    "key '{key}' looks like a credential/secret and is forbidden in mod config"
                ),
            });
        }
    }
    Ok(())
}

fn atomic_write_bytes(target: &Path, bytes: &[u8]) -> ModResult<()> {
    let parent = target.parent().ok_or_else(|| {
        ModError::UnsafePath("atomic write target has no parent directory".to_owned())
    })?;
    let fname = target
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| ModError::UnsafePath("invalid atomic write file name".to_owned()))?;
    let tmp = parent.join(format!(".{fname}.tmp"));
    fs::write(&tmp, bytes).map_err(|source| ModError::Io {
        context: "write temp file",
        path: tmp.clone(),
        source,
    })?;
    if let Err(source) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(ModError::Io {
            context: "atomic rename",
            path: target.to_path_buf(),
            source,
        });
    }
    Ok(())
}

//! Isolated per-script persistent storage and versioned configuration.
//!
//! Reuses path-confinement and symlink/reparse defenses from `hg-mod-engine::archive`.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use hg_mod_engine::{is_symlink_or_reparse_point, resolve_confined_path};
use serde::{Deserialize, Serialize};

use crate::api::{MAX_KEY_BYTES, MAX_STORAGE_VALUE_BYTES};
use crate::error::{ScriptError, ScriptResult};
use crate::manifest::ScriptConfigSchema;
use crate::script::ScriptId;

/// Hard upper bound for one serialized script configuration file (`128 KiB`).
pub const MAX_SCRIPT_CONFIG_BYTES: u64 = 128 * 1024;
/// Hard upper bound for the key-value data store file (`1 MiB`).
const KV_FILENAME: &str = "kv_store.json";
const CONFIG_FILENAME: &str = "config.json";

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

/// Versioned persisted configuration envelope for a single script.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScriptConfigFile {
    /// Schema version matching [`ScriptConfigSchema::schema_version`].
    pub schema_version: u32,
    /// Validated configuration entries.
    pub values: BTreeMap<String, serde_json::Value>,
}

/// Optional callback migrating configuration values from an older schema version.
pub type ScriptConfigMigrator = dyn Fn(
        u32,
        BTreeMap<String, serde_json::Value>,
    ) -> ScriptResult<BTreeMap<String, serde_json::Value>>
    + Send
    + Sync;

/// Validates a storage/config key string (strict ASCII `[a-zA-Z0-9_.-]`, non-empty, <= 64 B).
pub fn validate_storage_key(script_id: &ScriptId, key: &str) -> ScriptResult<()> {
    if key.is_empty() || key.len() > MAX_KEY_BYTES {
        return Err(ScriptError::StorageError {
            script_id: script_id.clone(),
            message: format!("key length must be within 1..={MAX_KEY_BYTES}"),
        });
    }
    if key.contains("..") || key.starts_with('.') || key.ends_with('.') {
        return Err(ScriptError::StorageError {
            script_id: script_id.clone(),
            message: format!("invalid key '{key}'"),
        });
    }
    if !key
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
    {
        return Err(ScriptError::StorageError {
            script_id: script_id.clone(),
            message: format!("key '{key}' contains disallowed characters"),
        });
    }
    Ok(())
}

/// Rejects keys that resemble credentials or secrets from ordinary script storage/config.
pub fn validate_secret_free_keys<V>(
    script_id: &ScriptId,
    values: &BTreeMap<String, V>,
) -> ScriptResult<()> {
    for key in values.keys() {
        let lower = key.to_ascii_lowercase();
        if FORBIDDEN_SECRET_KEYS.iter().any(|bad| lower.contains(bad)) {
            return Err(ScriptError::StorageError {
                script_id: script_id.clone(),
                message: format!(
                    "key '{key}' resembles a credential/secret and is forbidden in script config/storage"
                ),
            });
        }
    }
    Ok(())
}

/// Manages strictly isolated per-script namespaces beneath a canonical storage root.
#[derive(Debug, Clone)]
pub struct ScriptStorage {
    canonical_root: PathBuf,
    max_quota_bytes: u64,
}

impl ScriptStorage {
    /// Opens or creates the canonicalized script storage root directory.
    pub fn new(root: &Path, max_quota_bytes: u64) -> ScriptResult<Self> {
        fs::create_dir_all(root).map_err(|source| ScriptError::Io {
            context: "create script storage root",
            path: root.to_path_buf(),
            source,
        })?;
        if is_symlink_or_reparse_point(root).map_err(|e| ScriptError::UnsafePath(e.to_string()))? {
            return Err(ScriptError::UnsafePath(
                "script storage root must not be a symlink or reparse point".to_owned(),
            ));
        }
        let canonical_root = fs::canonicalize(root).map_err(|source| ScriptError::Io {
            context: "canonicalize script storage root",
            path: root.to_path_buf(),
            source,
        })?;
        Ok(Self {
            canonical_root,
            max_quota_bytes: max_quota_bytes.max(1024),
        })
    }

    /// Per-script storage quota in bytes.
    pub const fn max_quota_bytes(&self) -> u64 {
        self.max_quota_bytes
    }

    fn script_dir(&self, script_id: &ScriptId) -> ScriptResult<PathBuf> {
        let dir = resolve_confined_path(&self.canonical_root, script_id.as_str(), false)
            .map_err(|e| ScriptError::UnsafePath(e.to_string()))?;
        fs::create_dir_all(&dir).map_err(|source| ScriptError::Io {
            context: "create per-script storage dir",
            path: dir.clone(),
            source,
        })?;
        if is_symlink_or_reparse_point(&dir).map_err(|e| ScriptError::UnsafePath(e.to_string()))? {
            return Err(ScriptError::UnsafePath(format!(
                "per-script storage dir for '{script_id}' must not be a symlink or reparse point"
            )));
        }
        fs::canonicalize(&dir).map_err(|source| ScriptError::Io {
            context: "canonicalize per-script storage dir",
            path: dir,
            source,
        })
    }

    /// Loads a script's isolated key-value map (recovers cleanly to empty map on corruption,
    /// backing up the corrupt file as `kv_store.json.corrupt`).
    ///
    /// Returns `(entries, recovered_from_corruption)`.
    pub fn load_kv(&self, script_id: &ScriptId) -> ScriptResult<(BTreeMap<String, String>, bool)> {
        let dir = self.script_dir(script_id)?;
        let path = resolve_confined_path(&dir, KV_FILENAME, false)
            .map_err(|e| ScriptError::UnsafePath(e.to_string()))?;
        if !path.exists() {
            return Ok((BTreeMap::new(), false));
        }
        let raw = match read_bounded(&path, self.max_quota_bytes) {
            Ok(b) => b,
            Err(_) => {
                let _ = fs::rename(&path, path.with_extension("json.corrupt"));
                return Ok((BTreeMap::new(), true));
            }
        };
        match serde_json::from_slice::<BTreeMap<String, String>>(&raw) {
            Ok(map) => {
                for key in map.keys() {
                    if validate_storage_key(script_id, key).is_err() {
                        let _ = fs::rename(&path, path.with_extension("json.corrupt"));
                        return Ok((BTreeMap::new(), true));
                    }
                }
                Ok((map, false))
            }
            Err(_) => {
                let _ = fs::rename(&path, path.with_extension("json.corrupt"));
                Ok((BTreeMap::new(), true))
            }
        }
    }

    /// Atomically persists a script's key-value map after enforcing caller ownership,
    /// key validation, secret-key rejection, per-value cap, and total byte quota.
    pub fn save_kv_checked(
        &self,
        caller: &ScriptId,
        target: &ScriptId,
        entries: &BTreeMap<String, String>,
    ) -> ScriptResult<()> {
        if caller != target {
            return Err(ScriptError::StorageError {
                script_id: caller.clone(),
                message: format!("cross-script storage write denied (target '{target}')"),
            });
        }
        validate_secret_free_keys(target, entries)?;
        for (k, v) in entries {
            validate_storage_key(target, k)?;
            if v.len() > MAX_STORAGE_VALUE_BYTES {
                return Err(ScriptError::StorageError {
                    script_id: target.clone(),
                    message: format!(
                        "value for key '{k}' ({} bytes) exceeds limit {MAX_STORAGE_VALUE_BYTES}",
                        v.len()
                    ),
                });
            }
        }
        let encoded = serde_json::to_vec(entries).map_err(|e| ScriptError::StorageError {
            script_id: target.clone(),
            message: format!("failed to serialize kv store: {e}"),
        })?;
        if encoded.len() as u64 > self.max_quota_bytes {
            return Err(ScriptError::StorageError {
                script_id: target.clone(),
                message: format!(
                    "script storage quota exceeded ({} > {} bytes)",
                    encoded.len(),
                    self.max_quota_bytes
                ),
            });
        }
        let dir = self.script_dir(target)?;
        let path = resolve_confined_path(&dir, KV_FILENAME, false)
            .map_err(|e| ScriptError::UnsafePath(e.to_string()))?;
        atomic_write_bytes(&path, &encoded)
    }

    /// Loads a single key strictly for `caller == target`.
    pub fn read_kv_checked(
        &self,
        caller: &ScriptId,
        target: &ScriptId,
        key: &str,
    ) -> ScriptResult<Option<String>> {
        if caller != target {
            return Err(ScriptError::StorageError {
                script_id: caller.clone(),
                message: format!("cross-script storage read denied (target '{target}')"),
            });
        }
        validate_storage_key(target, key)?;
        let (map, _) = self.load_kv(target)?;
        Ok(map.get(key).cloned())
    }

    /// Loads or initializes versioned configuration for `script_id` with migration and
    /// corrupt-config backup recovery. Returns `(config, recovered_from_corruption)`.
    pub fn load_or_init_config(
        &self,
        script_id: &ScriptId,
        schema: &ScriptConfigSchema,
        migrator: Option<&ScriptConfigMigrator>,
    ) -> ScriptResult<(ScriptConfigFile, bool)> {
        let dir = self.script_dir(script_id)?;
        let path = resolve_confined_path(&dir, CONFIG_FILENAME, false)
            .map_err(|e| ScriptError::UnsafePath(e.to_string()))?;
        validate_secret_free_keys(script_id, &schema.defaults)?;

        if !path.exists() {
            let fresh = ScriptConfigFile {
                schema_version: schema.schema_version,
                values: schema.defaults.clone(),
            };
            self.save_config_checked(script_id, script_id, schema, &fresh)?;
            return Ok((fresh, false));
        }

        let raw = match read_bounded(&path, MAX_SCRIPT_CONFIG_BYTES) {
            Ok(b) => b,
            Err(_) => return self.recover_corrupt_config(script_id, &path, schema),
        };
        let parsed: ScriptConfigFile = match serde_json::from_slice(&raw) {
            Ok(p) => p,
            Err(_) => return self.recover_corrupt_config(script_id, &path, schema),
        };
        if parsed.schema_version > schema.schema_version {
            return Err(ScriptError::StorageError {
                script_id: script_id.clone(),
                message: format!(
                    "config schema version {} is newer than supported {}",
                    parsed.schema_version, schema.schema_version
                ),
            });
        }
        let mut values = if parsed.schema_version < schema.schema_version {
            let mig = migrator.ok_or_else(|| ScriptError::StorageError {
                script_id: script_id.clone(),
                message: format!(
                    "cannot migrate config from v{} to v{} without migrator",
                    parsed.schema_version, schema.schema_version
                ),
            })?;
            mig(parsed.schema_version, parsed.values)?
        } else {
            parsed.values
        };
        for (k, v) in &schema.defaults {
            values.entry(k.clone()).or_insert_with(|| v.clone());
        }
        let updated = ScriptConfigFile {
            schema_version: schema.schema_version,
            values,
        };
        validate_config_against_schema(script_id, schema, &updated)?;
        if parsed.schema_version != schema.schema_version {
            self.save_config_checked(script_id, script_id, schema, &updated)?;
        }
        Ok((updated, false))
    }

    /// Atomically persists validated config while rejecting cross-script writes.
    pub fn save_config_checked(
        &self,
        caller: &ScriptId,
        target: &ScriptId,
        schema: &ScriptConfigSchema,
        config: &ScriptConfigFile,
    ) -> ScriptResult<()> {
        if caller != target {
            return Err(ScriptError::StorageError {
                script_id: caller.clone(),
                message: format!("cross-script config write denied (target '{target}')"),
            });
        }
        validate_config_against_schema(target, schema, config)?;
        let encoded = serde_json::to_vec_pretty(config).map_err(|e| ScriptError::StorageError {
            script_id: target.clone(),
            message: format!("failed to serialize config: {e}"),
        })?;
        if encoded.len() as u64 > MAX_SCRIPT_CONFIG_BYTES {
            return Err(ScriptError::StorageError {
                script_id: target.clone(),
                message: format!(
                    "serialized config {} exceeds limit {MAX_SCRIPT_CONFIG_BYTES}",
                    encoded.len()
                ),
            });
        }
        let dir = self.script_dir(target)?;
        let path = resolve_confined_path(&dir, CONFIG_FILENAME, false)
            .map_err(|e| ScriptError::UnsafePath(e.to_string()))?;
        atomic_write_bytes(&path, &encoded)
    }

    /// Removes a script's isolated storage directory safely (refuses symlinks/escapes).
    pub fn remove_script_storage(&self, script_id: &ScriptId) -> ScriptResult<()> {
        let dir = resolve_confined_path(&self.canonical_root, script_id.as_str(), false)
            .map_err(|e| ScriptError::UnsafePath(e.to_string()))?;
        if !dir.exists() {
            return Ok(());
        }
        if is_symlink_or_reparse_point(&dir).map_err(|e| ScriptError::UnsafePath(e.to_string()))? {
            return Err(ScriptError::UnsafePath(format!(
                "refusing to remove symlink/reparse storage dir for '{script_id}'"
            )));
        }
        let canon = fs::canonicalize(&dir).map_err(|source| ScriptError::Io {
            context: "canonicalize script dir for removal",
            path: dir.clone(),
            source,
        })?;
        if !canon.starts_with(&self.canonical_root) || canon == self.canonical_root {
            return Err(ScriptError::UnsafePath(
                "script storage removal path escapes storage root".to_owned(),
            ));
        }
        fs::remove_dir_all(&canon).map_err(|source| ScriptError::Io {
            context: "remove script storage dir",
            path: canon,
            source,
        })
    }

    fn recover_corrupt_config(
        &self,
        script_id: &ScriptId,
        path: &Path,
        schema: &ScriptConfigSchema,
    ) -> ScriptResult<(ScriptConfigFile, bool)> {
        let _ = fs::rename(path, path.with_extension("json.corrupt"));
        let fresh = ScriptConfigFile {
            schema_version: schema.schema_version,
            values: schema.defaults.clone(),
        };
        self.save_config_checked(script_id, script_id, schema, &fresh)?;
        Ok((fresh, true))
    }
}

fn validate_config_against_schema(
    script_id: &ScriptId,
    schema: &ScriptConfigSchema,
    config: &ScriptConfigFile,
) -> ScriptResult<()> {
    if config.schema_version != schema.schema_version {
        return Err(ScriptError::StorageError {
            script_id: script_id.clone(),
            message: format!(
                "config schema mismatch (expected {}, got {})",
                schema.schema_version, config.schema_version
            ),
        });
    }
    validate_secret_free_keys(script_id, &config.values)?;
    if !schema.allowed_keys.is_empty() {
        for key in config.values.keys() {
            if !schema.allowed_keys.contains(key) {
                return Err(ScriptError::StorageError {
                    script_id: script_id.clone(),
                    message: format!("unknown config key '{key}' rejected by schema"),
                });
            }
        }
    }
    Ok(())
}

fn read_bounded(path: &Path, limit: u64) -> ScriptResult<Vec<u8>> {
    let f = File::open(path).map_err(|source| ScriptError::Io {
        context: "open script storage file",
        path: path.to_path_buf(),
        source,
    })?;
    let mut buf = Vec::new();
    f.take(limit.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|source| ScriptError::Io {
            context: "read script storage file",
            path: path.to_path_buf(),
            source,
        })?;
    if buf.len() as u64 > limit {
        return Err(ScriptError::UnsafePath(format!(
            "script storage file exceeds limit {limit} bytes"
        )));
    }
    Ok(buf)
}

fn atomic_write_bytes(target: &Path, bytes: &[u8]) -> ScriptResult<()> {
    let parent = target
        .parent()
        .ok_or_else(|| ScriptError::UnsafePath("atomic write target has no parent".to_owned()))?;
    let fname = target
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| ScriptError::UnsafePath("invalid atomic write filename".to_owned()))?;
    let tmp = parent.join(format!(".{fname}.tmp"));
    fs::write(&tmp, bytes).map_err(|source| ScriptError::Io {
        context: "write script temp file",
        path: tmp.clone(),
        source,
    })?;
    if let Err(source) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(ScriptError::Io {
            context: "atomic rename script file",
            path: target.to_path_buf(),
            source,
        });
    }
    Ok(())
}

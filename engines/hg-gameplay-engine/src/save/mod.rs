//! Versioned gameplay save/load persistence with SHA-256 integrity, atomic writes,
//! path confinement, symlink rejection, migration hooks, and corrupt-file recovery.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use hg_mod_engine::{is_symlink_or_reparse_point, resolve_confined_path, sha256_hex};
use serde::{Deserialize, Serialize};

use crate::error::{GameplayError, GameplayResult};
use crate::inventory::InventorySnapshot;
use crate::player::PlayerState;
use crate::rules::GameRulesConfig;
use crate::state::GameStateVersion;

/// Current supported save format version.
pub const GAMEPLAY_SAVE_FORMAT_VERSION: u32 = 1;
/// Hard upper bound for a single serialized gameplay save file (`8 MiB`).
pub const MAX_GAMEPLAY_SAVE_BYTES: u64 = 8 * 1024 * 1024;

/// Core persisted gameplay state payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameplaySaveData {
    /// Save schema format version (`GAMEPLAY_SAVE_FORMAT_VERSION`).
    pub format_version: u32,
    /// Authoritative simulation tick at save time.
    pub simulation_tick: u64,
    /// Authoritative state version at save time.
    pub state_version: GameStateVersion,
    /// Versioned game rules snapshot.
    pub rules: GameRulesConfig,
    /// Persisted players.
    pub players: Vec<PlayerState>,
    /// Persisted inventories.
    pub inventories: Vec<InventorySnapshot>,
}

/// On-disk envelope pairing serialized save JSON with its SHA-256 digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SaveEnvelope {
    format_version: u32,
    sha256: String,
    payload_json: String,
}

/// Optional migration callback transforming an older [`GameplaySaveData`] version to current.
pub type SaveMigrator = dyn Fn(GameplaySaveData) -> GameplayResult<GameplaySaveData> + Send + Sync;

/// Confined save-slot manager reusing `hg-mod-engine` path-confinement and symlink defenses.
#[derive(Debug)]
pub struct GameplaySaveStore {
    canonical_root: PathBuf,
    failure_count: u64,
}

impl GameplaySaveStore {
    /// Opens or creates a canonicalized save directory (rejects symlinks/reparse points).
    pub fn new(root: &Path) -> GameplayResult<Self> {
        fs::create_dir_all(root).map_err(|source| GameplayError::Io {
            context: "create gameplay save root",
            path: root.to_path_buf(),
            source,
        })?;
        if is_symlink_or_reparse_point(root).map_err(|e| GameplayError::SaveError(e.to_string()))? {
            return Err(GameplayError::SaveError(
                "gameplay save root must not be a symlink or reparse point".to_owned(),
            ));
        }
        let canonical_root = fs::canonicalize(root).map_err(|source| GameplayError::Io {
            context: "canonicalize gameplay save root",
            path: root.to_path_buf(),
            source,
        })?;
        Ok(Self {
            canonical_root,
            failure_count: 0,
        })
    }

    fn slot_path(&self, slot_name: &str) -> GameplayResult<PathBuf> {
        if slot_name.is_empty()
            || slot_name.len() > 64
            || !slot_name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(GameplayError::SaveError(format!(
                "invalid save slot name '{slot_name}'"
            )));
        }
        let filename = format!("{slot_name}.hgsave");
        resolve_confined_path(&self.canonical_root, &filename, false)
            .map_err(|e| GameplayError::SaveError(e.to_string()))
    }

    /// Validates and atomically writes `data` into `slot_name`.
    pub fn save_atomic(&mut self, slot_name: &str, data: &GameplaySaveData) -> GameplayResult<()> {
        if data.format_version != GAMEPLAY_SAVE_FORMAT_VERSION {
            self.failure_count += 1;
            return Err(GameplayError::SaveError(format!(
                "cannot save unsupported format version {}",
                data.format_version
            )));
        }
        // Reject obvious secret-like rule keys before persisting.
        for key in data.rules.values.keys() {
            let lower = key.to_ascii_lowercase();
            if ["password", "secret", "token", "private_key", "api_key"]
                .iter()
                .any(|bad| lower.contains(bad))
            {
                self.failure_count += 1;
                return Err(GameplayError::SaveError(format!(
                    "secret-like rule key '{key}' is forbidden in gameplay saves"
                )));
            }
        }
        let payload_json = serde_json::to_string(data)
            .map_err(|e| GameplayError::SaveError(format!("serialize payload failed: {e}")))?;
        let env = SaveEnvelope {
            format_version: data.format_version,
            sha256: sha256_hex(payload_json.as_bytes()),
            payload_json,
        };
        let encoded = serde_json::to_vec_pretty(&env)
            .map_err(|e| GameplayError::SaveError(format!("serialize envelope failed: {e}")))?;
        if encoded.len() as u64 > MAX_GAMEPLAY_SAVE_BYTES {
            self.failure_count += 1;
            return Err(GameplayError::SaveError(format!(
                "save size {} exceeds limit {MAX_GAMEPLAY_SAVE_BYTES}",
                encoded.len()
            )));
        }
        let path = self.slot_path(slot_name)?;
        let tmp = path.with_extension("hgsave.tmp");
        fs::write(&tmp, &encoded).map_err(|source| GameplayError::Io {
            context: "write temp gameplay save",
            path: tmp.clone(),
            source,
        })?;
        if let Err(source) = fs::rename(&tmp, &path) {
            let _ = fs::remove_file(&tmp);
            self.failure_count += 1;
            return Err(GameplayError::Io {
                context: "atomic rename gameplay save",
                path,
                source,
            });
        }
        Ok(())
    }

    /// Loads and verifies `slot_name` with SHA-256 check, migration support, and corrupt-file
    /// backup recovery. Returns `(Option<GameplaySaveData>, recovered_from_corruption)`.
    pub fn load_verified(
        &mut self,
        slot_name: &str,
        migrator: Option<&SaveMigrator>,
    ) -> GameplayResult<(Option<GameplaySaveData>, bool)> {
        let path = self.slot_path(slot_name)?;
        if !path.exists() {
            return Ok((None, false));
        }
        let raw = match read_bounded(&path, MAX_GAMEPLAY_SAVE_BYTES) {
            Ok(b) => b,
            Err(_) => {
                self.quarantine_corrupt(&path);
                return Ok((None, true));
            }
        };
        let env: SaveEnvelope = match serde_json::from_slice(&raw) {
            Ok(e) => e,
            Err(_) => {
                self.quarantine_corrupt(&path);
                return Ok((None, true));
            }
        };
        let computed = sha256_hex(env.payload_json.as_bytes());
        if computed != env.sha256 {
            self.quarantine_corrupt(&path);
            return Ok((None, true));
        }
        let parsed: GameplaySaveData = match serde_json::from_str(&env.payload_json) {
            Ok(d) => d,
            Err(_) => {
                self.quarantine_corrupt(&path);
                return Ok((None, true));
            }
        };
        if parsed.format_version > GAMEPLAY_SAVE_FORMAT_VERSION {
            self.failure_count += 1;
            return Err(GameplayError::SaveError(format!(
                "save format version {} is newer than supported {}",
                parsed.format_version, GAMEPLAY_SAVE_FORMAT_VERSION
            )));
        }
        let data = if parsed.format_version < GAMEPLAY_SAVE_FORMAT_VERSION {
            let mig = migrator.ok_or_else(|| {
                self.failure_count += 1;
                GameplayError::SaveError(format!(
                    "cannot migrate save from v{} to v{} without migrator",
                    parsed.format_version, GAMEPLAY_SAVE_FORMAT_VERSION
                ))
            })?;
            mig(parsed)?
        } else {
            parsed
        };
        Ok((Some(data), false))
    }

    /// Total save/load failures recorded.
    pub const fn failure_count(&self) -> u64 {
        self.failure_count
    }

    fn quarantine_corrupt(&mut self, path: &Path) {
        self.failure_count += 1;
        let _ = fs::rename(path, path.with_extension("hgsave.corrupt"));
    }
}

fn read_bounded(path: &Path, limit: u64) -> GameplayResult<Vec<u8>> {
    let f = File::open(path).map_err(|source| GameplayError::Io {
        context: "open gameplay save",
        path: path.to_path_buf(),
        source,
    })?;
    let mut buf = Vec::new();
    f.take(limit.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|source| GameplayError::Io {
            context: "read gameplay save",
            path: path.to_path_buf(),
            source,
        })?;
    if buf.len() as u64 > limit {
        return Err(GameplayError::SaveError(format!(
            "save file exceeds limit {limit} bytes"
        )));
    }
    Ok(buf)
}

//! Minecraft Java Edition 26.3 world metadata (`level.dat` and `world_gen_settings.dat`).
//!
//! Reflects the 26.1+ / 26.3 split where `WorldGenSettings` moved out of `level.dat`
//! into `data/minecraft/world_gen_settings.dat`, and `level.dat` gained `version_history`,
//! `singleplayer_uuid`, and `difficulty_settings`.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::loader::{McWorldError, McWorldResult};
use super::nbt::{read_nbt_auto, NbtLimits, NbtTag};

/// Maximum metadata `.dat` file size accepted (4 MiB).
const MAX_METADATA_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Difficulty settings compound extracted from 26.x `level.dat` (`difficulty_settings`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McDifficultySettings {
    /// Difficulty name (e.g. `"peaceful"`, `"easy"`, `"normal"`, `"hard"`).
    pub difficulty: String,
    /// Whether hardcore mode is enabled.
    pub hardcore: bool,
    /// Whether difficulty is locked.
    pub locked: bool,
}

/// Global world metadata parsed from `level.dat`.
#[derive(Debug, Clone, PartialEq)]
pub struct McLevelMetadata {
    /// World display name (`LevelName`).
    pub level_name: String,
    /// Minecraft `DataVersion` (e.g. `5023` for Java Edition 26.3).
    pub data_version: Option<i32>,
    /// Version display name from `Version.Name` if present.
    pub version_name: Option<String>,
    /// Whether the version is a snapshot (`Version.Snapshot`).
    pub is_snapshot: Option<bool>,
    /// Prior data versions recorded in 26.3 `version_history` (if present).
    pub version_history: Vec<i32>,
    /// Default game type ID (`GameType`).
    pub game_type: Option<i32>,
    /// Spawn block coordinates (`[x, y, z]`) from `spawn.pos` or legacy `SpawnX/Y/Z`.
    pub spawn_pos: Option<[i32; 3]>,
    /// Last played timestamp in Unix milliseconds (`LastPlayed`).
    pub last_played_ms: Option<i64>,
    /// Game time in ticks (`Time`).
    pub game_time: Option<i64>,
    /// Singleplayer UUID ints introduced in 26.1+ (`singleplayer_uuid`).
    pub singleplayer_uuid: Option<[i32; 4]>,
    /// Structured difficulty settings (26.x `difficulty_settings` or legacy `Difficulty`).
    pub difficulty: Option<McDifficultySettings>,
    /// True if inline legacy `WorldGenSettings` was still found inside `level.dat`.
    pub has_inline_world_gen_settings: bool,
    /// True if this world reports `DataVersion == 5023` (Minecraft Java Edition 26.3).
    pub is_mc_26_3: bool,
    /// Unrecognized `Data` compound tags preserved verbatim.
    pub extra_nbt: BTreeMap<String, NbtTag>,
}

impl McLevelMetadata {
    /// Reads and parses `level.dat` from disk without modifying it.
    pub fn from_file(path: &Path, limits: &NbtLimits) -> McWorldResult<Self> {
        let bytes = read_safe_file(path, MAX_METADATA_FILE_BYTES)?;
        Self::from_bytes(&bytes, limits)
    }

    /// Parses raw or GZip/Zlib-compressed `level.dat` bytes.
    pub fn from_bytes(bytes: &[u8], limits: &NbtLimits) -> McWorldResult<Self> {
        let (_name, root) = read_nbt_auto(bytes, limits)?;
        let root_map = root.as_compound().ok_or_else(|| {
            McWorldError::InvalidMetadata("level.dat root is not compound".into())
        })?;
        let data = root_map
            .get("Data")
            .and_then(NbtTag::as_compound)
            .ok_or_else(|| {
                McWorldError::InvalidMetadata("level.dat missing 'Data' compound".into())
            })?;

        let level_name = data
            .get("LevelName")
            .and_then(NbtTag::as_str)
            .unwrap_or("Unnamed World")
            .to_string();

        let version_compound = data.get("Version").and_then(NbtTag::as_compound);
        let data_version = data
            .get("DataVersion")
            .and_then(NbtTag::as_i32)
            .or_else(|| {
                version_compound
                    .and_then(|v| v.get("Id"))
                    .and_then(NbtTag::as_i32)
            });
        let version_name = version_compound
            .and_then(|v| v.get("Name"))
            .and_then(NbtTag::as_str)
            .map(str::to_string);
        let is_snapshot = version_compound
            .and_then(|v| v.get("Snapshot"))
            .and_then(NbtTag::as_i8)
            .map(|b| b != 0);

        let version_history = parse_version_history(data.get("version_history"));
        let game_type = data.get("GameType").and_then(NbtTag::as_i32);
        let spawn_pos = parse_spawn_pos(data);
        let last_played_ms = data.get("LastPlayed").and_then(NbtTag::as_i64);
        let game_time = data.get("Time").and_then(NbtTag::as_i64);
        let singleplayer_uuid = data
            .get("singleplayer_uuid")
            .and_then(NbtTag::as_int_array)
            .and_then(|arr| <[i32; 4]>::try_from(arr).ok());
        let difficulty = parse_difficulty(data);
        let has_inline_world_gen_settings = data.contains_key("WorldGenSettings");
        let is_mc_26_3 = data_version == Some(super::chunk::MINECRAFT_26_3_DATA_VERSION);

        let mut extra_nbt = BTreeMap::new();
        for (k, v) in data {
            if !matches!(
                k.as_str(),
                "LevelName"
                    | "DataVersion"
                    | "Version"
                    | "version_history"
                    | "GameType"
                    | "spawn"
                    | "SpawnX"
                    | "SpawnY"
                    | "SpawnZ"
                    | "LastPlayed"
                    | "Time"
                    | "singleplayer_uuid"
                    | "difficulty_settings"
                    | "Difficulty"
                    | "hardcore"
                    | "DifficultyLocked"
            ) {
                extra_nbt.insert(k.clone(), v.clone());
            }
        }

        Ok(Self {
            level_name,
            data_version,
            version_name,
            is_snapshot,
            version_history,
            game_type,
            spawn_pos,
            last_played_ms,
            game_time,
            singleplayer_uuid,
            difficulty,
            has_inline_world_gen_settings,
            is_mc_26_3,
            extra_nbt,
        })
    }
}

/// Companion world-generation metadata parsed from `data/minecraft/world_gen_settings.dat`
/// (26.1+ / 26.3 split layout) or fallback `WorldGenSettings` inside legacy `level.dat`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McWorldGenSettings {
    /// World seed (`seed`).
    pub seed: Option<i64>,
    /// Whether structures are generated (`generate_features`).
    pub generate_features: Option<bool>,
    /// Whether bonus chest is enabled (`bonus_chest`).
    pub bonus_chest: Option<bool>,
    /// Registered dimension keys discovered under `dimensions`.
    pub dimensions: Vec<String>,
    /// Source file label (`"data/minecraft/world_gen_settings.dat"` or `"level.dat#WorldGenSettings"`).
    pub source: String,
}

impl McWorldGenSettings {
    /// Reads `data/minecraft/world_gen_settings.dat` safely.
    pub fn from_file(path: &Path, limits: &NbtLimits) -> McWorldResult<Self> {
        let bytes = read_safe_file(path, MAX_METADATA_FILE_BYTES)?;
        Self::from_bytes(&bytes, "data/minecraft/world_gen_settings.dat", limits)
    }

    /// Parses raw or compressed `world_gen_settings.dat` bytes.
    pub fn from_bytes(bytes: &[u8], source: &str, limits: &NbtLimits) -> McWorldResult<Self> {
        let (_name, root) = read_nbt_auto(bytes, limits)?;
        let root_map = root.as_compound().ok_or_else(|| {
            McWorldError::InvalidMetadata("world_gen_settings root is not compound".into())
        })?;
        // SavedData files wrap payload in `data`, while raw/inline tags place keys directly.
        let payload = root_map
            .get("data")
            .and_then(NbtTag::as_compound)
            .unwrap_or(root_map);
        Ok(Self::from_compound(payload, source))
    }

    fn from_compound(map: &BTreeMap<String, NbtTag>, source: &str) -> Self {
        let seed = map.get("seed").and_then(NbtTag::as_i64);
        let generate_features = map
            .get("generate_features")
            .and_then(NbtTag::as_i8)
            .map(|b| b != 0);
        let bonus_chest = map
            .get("bonus_chest")
            .and_then(NbtTag::as_i8)
            .map(|b| b != 0);
        let dimensions = map
            .get("dimensions")
            .and_then(NbtTag::as_compound)
            .map(|d| d.keys().cloned().collect())
            .unwrap_or_default();
        Self {
            seed,
            generate_features,
            bonus_chest,
            dimensions,
            source: source.to_string(),
        }
    }
}

fn parse_version_history(tag: Option<&NbtTag>) -> Vec<i32> {
    let Some(items) = tag.and_then(NbtTag::as_list) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            item.as_i32().or_else(|| {
                item.as_compound()
                    .and_then(|m| m.get("id").or_else(|| m.get("Id")))
                    .and_then(NbtTag::as_i32)
            })
        })
        .collect()
}

fn parse_spawn_pos(data: &BTreeMap<String, NbtTag>) -> Option<[i32; 3]> {
    if let Some(arr) = data
        .get("spawn")
        .and_then(NbtTag::as_compound)
        .and_then(|s| s.get("pos"))
        .and_then(NbtTag::as_int_array)
    {
        if let Ok(pos) = <[i32; 3]>::try_from(arr) {
            return Some(pos);
        }
    }
    let x = data.get("SpawnX").and_then(NbtTag::as_i32)?;
    let y = data.get("SpawnY").and_then(NbtTag::as_i32)?;
    let z = data.get("SpawnZ").and_then(NbtTag::as_i32)?;
    Some([x, y, z])
}

fn parse_difficulty(data: &BTreeMap<String, NbtTag>) -> Option<McDifficultySettings> {
    if let Some(ds) = data
        .get("difficulty_settings")
        .and_then(NbtTag::as_compound)
    {
        let difficulty = ds
            .get("difficulty")
            .and_then(NbtTag::as_str)
            .unwrap_or("normal")
            .to_string();
        let hardcore = ds.get("hardcore").and_then(NbtTag::as_i8).unwrap_or(0) != 0;
        let locked = ds.get("locked").and_then(NbtTag::as_i8).unwrap_or(0) != 0;
        return Some(McDifficultySettings {
            difficulty,
            hardcore,
            locked,
        });
    }
    let legacy_id = data.get("Difficulty").and_then(NbtTag::as_i8)?;
    let difficulty = match legacy_id {
        0 => "peaceful",
        1 => "easy",
        2 => "normal",
        3 => "hard",
        _ => "unknown",
    }
    .to_string();
    let hardcore = data.get("hardcore").and_then(NbtTag::as_i8).unwrap_or(0) != 0;
    let locked = data
        .get("DifficultyLocked")
        .and_then(NbtTag::as_i8)
        .unwrap_or(0)
        != 0;
    Some(McDifficultySettings {
        difficulty,
        hardcore,
        locked,
    })
}

fn read_safe_file(path: &Path, max_bytes: u64) -> McWorldResult<Vec<u8>> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| McWorldError::Io(format!("stat {}: {e}", path.display())))?;
    if meta.file_type().is_symlink() {
        return Err(McWorldError::UnsafePath(format!(
            "refusing symlink metadata file {}",
            path.display()
        )));
    }
    if meta.len() > max_bytes {
        return Err(McWorldError::InvalidMetadata(format!(
            "metadata file {} ({} bytes) exceeds limit {max_bytes}",
            path.display(),
            meta.len()
        )));
    }
    fs::read(path).map_err(|e| McWorldError::Io(format!("read {}: {e}", path.display())))
}

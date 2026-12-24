//! Additional Minecraft Java Edition 26.3 world data structures:
//! - Stored lighting nibble arrays (`BlockLight`, `SkyLight` — exact `2,048` bytes each).
//! - Block entities (`block_entities` list inside terrain chunks).
//! - Entity region chunks (`dimensions/minecraft/<dim>/entities/r.<rx>.<rz>.mca`).
//! - Point of Interest (POI) region chunks (`dimensions/minecraft/<dim>/poi/r.<rx>.<rz>.mca`).
//! - Standalone game rules (`data/minecraft/game_rules.dat`).
//!
//! All structures preserve unknown NBT tags losslessly so read-only inspection never
//! discards or destructively normalizes unrecognized fields.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::CHUNK_SIZE;

use super::loader::{McWorldError, McWorldResult};
use super::nbt::{read_nbt_auto, NbtLimits, NbtTag};

/// Exact byte length of a `16×16×16` 4-bit nibble light section (`4,096 / 2 = 2,048`).
pub const LIGHT_SECTION_BYTES: usize = 2048;
/// Maximum `game_rules.dat` file size accepted (1 MiB).
const MAX_GAME_RULES_FILE_BYTES: u64 = 1024 * 1024;

/// Preserved 4-bit nibble lighting array (`BlockLight` or `SkyLight`) for one `16×16×16` section.
///
/// Stores the original unmodified byte array without fabricating or simulating light values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McLightSection {
    raw: Vec<u8>,
}

impl McLightSection {
    /// Validates and wraps a raw `2,048`-byte NBT `TAG_Byte_Array`.
    pub fn from_i8_slice(bytes: &[i8], label: &str) -> McWorldResult<Self> {
        if bytes.len() != LIGHT_SECTION_BYTES {
            return Err(McWorldError::InvalidChunk(format!(
                "{label} length {} != expected {LIGHT_SECTION_BYTES} bytes",
                bytes.len()
            )));
        }
        Ok(Self {
            raw: bytes.iter().map(|&b| b as u8).collect(),
        })
    }

    /// Reads the 4-bit light level (`0..=15`) at section-local `(x, y, z)`.
    pub fn level_at(&self, x: usize, y: usize, z: usize) -> McWorldResult<u8> {
        if x >= CHUNK_SIZE || y >= CHUNK_SIZE || z >= CHUNK_SIZE {
            return Err(McWorldError::InvalidChunk(format!(
                "light coordinate ({x}, {y}, {z}) out of bounds"
            )));
        }
        let idx = x + z * CHUNK_SIZE + y * CHUNK_SIZE * CHUNK_SIZE;
        let byte = self.raw[idx / 2];
        Ok(if (idx & 1) == 0 {
            byte & 0x0F
        } else {
            (byte >> 4) & 0x0F
        })
    }

    /// Returns the unmodified `2,048`-byte nibble array.
    pub fn raw_bytes(&self) -> &[u8] {
        &self.raw
    }
}

/// Decoded block entity entry (`block_entities`) with full raw NBT preservation.
#[derive(Debug, Clone, PartialEq)]
pub struct McBlockEntity {
    /// Namespaced block-entity ID (e.g. `"minecraft:chest"`).
    pub id: String,
    /// Block X world coordinate.
    pub x: i32,
    /// Block Y world coordinate.
    pub y: i32,
    /// Block Z world coordinate.
    pub z: i32,
    /// Optional `keepPacked` flag.
    pub keep_packed: bool,
    /// Complete original compound NBT preserving unknown and type-specific fields.
    pub raw_nbt: BTreeMap<String, NbtTag>,
}

impl McBlockEntity {
    /// Parses a block-entity entry from a chunk's `block_entities` list.
    pub fn from_nbt(tag: &NbtTag) -> McWorldResult<Self> {
        let map = tag
            .as_compound()
            .ok_or_else(|| McWorldError::InvalidChunk("block entity is not TAG_Compound".into()))?;
        let id = map
            .get("id")
            .and_then(NbtTag::as_str)
            .ok_or_else(|| McWorldError::InvalidChunk("block entity missing 'id'".into()))?
            .to_string();
        let x = map
            .get("x")
            .and_then(NbtTag::as_i32)
            .ok_or_else(|| McWorldError::InvalidChunk("block entity missing 'x'".into()))?;
        let y = map
            .get("y")
            .and_then(NbtTag::as_i32)
            .ok_or_else(|| McWorldError::InvalidChunk("block entity missing 'y'".into()))?;
        let z = map
            .get("z")
            .and_then(NbtTag::as_i32)
            .ok_or_else(|| McWorldError::InvalidChunk("block entity missing 'z'".into()))?;
        let keep_packed = map.get("keepPacked").and_then(NbtTag::as_i8).unwrap_or(0) != 0;
        Ok(Self {
            id,
            x,
            y,
            z,
            keep_packed,
            raw_nbt: map.clone(),
        })
    }
}

/// Decoded ordinary entity record from an `entities/r.<rx>.<rz>.mca` chunk file.
#[derive(Debug, Clone, PartialEq)]
pub struct McEntityRecord {
    /// Namespaced entity ID (e.g. `"minecraft:villager"`).
    pub id: String,
    /// World position `[x, y, z]` parsed from `Pos` double list when present.
    pub pos: Option<[f64; 3]>,
    /// Optional 128-bit UUID stored as 4 signed ints (`UUID`).
    pub uuid: Option<[i32; 4]>,
    /// Complete original compound NBT preserving unknown fields and passengers.
    pub raw_nbt: BTreeMap<String, NbtTag>,
}

impl McEntityRecord {
    /// Parses a single entity entry from an entity chunk's `Entities` list.
    pub fn from_nbt(tag: &NbtTag) -> McWorldResult<Self> {
        let map = tag.as_compound().ok_or_else(|| {
            McWorldError::InvalidChunk("entity record is not TAG_Compound".into())
        })?;
        let id = map
            .get("id")
            .and_then(NbtTag::as_str)
            .ok_or_else(|| McWorldError::InvalidChunk("entity record missing 'id'".into()))?
            .to_string();
        let pos = map.get("Pos").and_then(NbtTag::as_list).and_then(|list| {
            if list.len() != 3 {
                return None;
            }
            Some([list[0].as_f64()?, list[1].as_f64()?, list[2].as_f64()?])
        });
        let uuid = map
            .get("UUID")
            .and_then(NbtTag::as_int_array)
            .and_then(|arr| <[i32; 4]>::try_from(arr).ok());
        Ok(Self {
            id,
            pos,
            uuid,
            raw_nbt: map.clone(),
        })
    }
}

/// Decoded chunk record from `dimensions/minecraft/<dim>/entities/r.<rx>.<rz>.mca`.
#[derive(Debug, Clone, PartialEq)]
pub struct McEntityChunk {
    /// Chunk `DataVersion`.
    pub data_version: Option<i32>,
    /// Chunk position `[chunk_x, chunk_z]` from `Position`.
    pub position: [i32; 2],
    /// Parsed entity records in file order.
    pub entities: Vec<McEntityRecord>,
    /// Unknown top-level tags preserved verbatim.
    pub extra_nbt: BTreeMap<String, NbtTag>,
}

impl McEntityChunk {
    /// Parses an entity region chunk root NBT compound.
    pub fn from_nbt(root: &NbtTag) -> McWorldResult<Self> {
        let map = root.as_compound().ok_or_else(|| {
            McWorldError::InvalidChunk("entity chunk root is not compound".into())
        })?;
        let data_version = map.get("DataVersion").and_then(NbtTag::as_i32);
        let position = map
            .get("Position")
            .and_then(NbtTag::as_int_array)
            .and_then(|arr| <[i32; 2]>::try_from(arr).ok())
            .ok_or_else(|| {
                McWorldError::InvalidChunk("entity chunk missing valid Position".into())
            })?;

        let mut entities = Vec::new();
        if let Some(list) = map.get("Entities").and_then(NbtTag::as_list) {
            for item in list {
                entities.push(McEntityRecord::from_nbt(item)?);
            }
        }

        let mut extra_nbt = BTreeMap::new();
        for (k, v) in map {
            if !matches!(k.as_str(), "DataVersion" | "Position" | "Entities") {
                extra_nbt.insert(k.clone(), v.clone());
            }
        }

        Ok(Self {
            data_version,
            position,
            entities,
            extra_nbt,
        })
    }
}

/// Decoded Point of Interest record inside a `poi/` section.
#[derive(Debug, Clone, PartialEq)]
pub struct McPoiRecord {
    /// World block position `[x, y, z]`.
    pub pos: [i32; 3],
    /// Namespaced POI type (e.g. `"minecraft:home"`, `"minecraft:nether_portal"`).
    pub poi_type: String,
    /// Remaining claimable ticket count (`free_tickets`).
    pub free_tickets: i32,
    /// Complete original compound NBT preserving unknown fields.
    pub raw_nbt: BTreeMap<String, NbtTag>,
}

/// Decoded vertical POI section inside `dimensions/minecraft/<dim>/poi/r.<rx>.<rz>.mca`.
#[derive(Debug, Clone, PartialEq)]
pub struct McPoiSection {
    /// Section Y index.
    pub section_y: i32,
    /// Whether the cached POI records are marked valid (`Valid == 1`).
    pub valid: bool,
    /// Parsed POI records inside this section.
    pub records: Vec<McPoiRecord>,
}

/// Decoded chunk record from `dimensions/minecraft/<dim>/poi/r.<rx>.<rz>.mca`.
#[derive(Debug, Clone, PartialEq)]
pub struct McPoiChunk {
    /// Chunk `DataVersion`.
    pub data_version: Option<i32>,
    /// POI sections keyed by section Y coordinate.
    pub sections: BTreeMap<i32, McPoiSection>,
    /// Unknown top-level tags preserved verbatim.
    pub extra_nbt: BTreeMap<String, NbtTag>,
}

impl McPoiChunk {
    /// Parses a POI region chunk root NBT compound.
    pub fn from_nbt(root: &NbtTag) -> McWorldResult<Self> {
        let map = root
            .as_compound()
            .ok_or_else(|| McWorldError::InvalidChunk("POI chunk root is not compound".into()))?;
        let data_version = map.get("DataVersion").and_then(NbtTag::as_i32);

        let mut sections = BTreeMap::new();
        if let Some(sec_map) = map.get("Sections").and_then(NbtTag::as_compound) {
            for (key, val) in sec_map {
                let section_y: i32 = key.parse().map_err(|_| {
                    McWorldError::InvalidChunk(format!("invalid POI section key '{key}'"))
                })?;
                let s_map = val.as_compound().ok_or_else(|| {
                    McWorldError::InvalidChunk(format!("POI section '{key}' is not compound"))
                })?;
                let valid = s_map.get("Valid").and_then(NbtTag::as_i8).unwrap_or(0) != 0;
                let mut records = Vec::new();
                if let Some(list) = s_map.get("Records").and_then(NbtTag::as_list) {
                    for rec in list {
                        let r_map = rec.as_compound().ok_or_else(|| {
                            McWorldError::InvalidChunk("POI record is not compound".into())
                        })?;
                        let pos = r_map
                            .get("pos")
                            .and_then(NbtTag::as_int_array)
                            .and_then(|arr| <[i32; 3]>::try_from(arr).ok())
                            .ok_or_else(|| {
                                McWorldError::InvalidChunk("POI record missing valid 'pos'".into())
                            })?;
                        let poi_type = r_map
                            .get("type")
                            .and_then(NbtTag::as_str)
                            .ok_or_else(|| {
                                McWorldError::InvalidChunk("POI record missing 'type'".into())
                            })?
                            .to_string();
                        let free_tickets = r_map
                            .get("free_tickets")
                            .and_then(NbtTag::as_i32)
                            .unwrap_or(0);
                        records.push(McPoiRecord {
                            pos,
                            poi_type,
                            free_tickets,
                            raw_nbt: r_map.clone(),
                        });
                    }
                }
                sections.insert(
                    section_y,
                    McPoiSection {
                        section_y,
                        valid,
                        records,
                    },
                );
            }
        }

        let mut extra_nbt = BTreeMap::new();
        for (k, v) in map {
            if !matches!(k.as_str(), "DataVersion" | "Sections") {
                extra_nbt.insert(k.clone(), v.clone());
            }
        }

        Ok(Self {
            data_version,
            sections,
            extra_nbt,
        })
    }
}

/// Typed representation of a parsed game-rule value from `data/minecraft/game_rules.dat`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum McGameRuleValue {
    /// Boolean rule (`TAG_Byte` or `"true"`/`"false"` string).
    Bool(bool),
    /// Integer rule (`TAG_Int` or numeric string).
    Int(i32),
    /// Floating-point rule (`TAG_Float`/`TAG_Double`).
    Float(f64),
    /// Raw string rule (preserves unrecognized rule syntax).
    String(String),
    /// Unrecognized NBT tag type retained as type-id descriptor (raw tag kept in `raw_nbt`).
    UnsupportedTagType(u8),
}

/// World game rules parsed from Minecraft 26.x `data/minecraft/game_rules.dat`.
#[derive(Debug, Clone, PartialEq)]
pub struct McGameRules {
    /// Structured values keyed by rule identifier (e.g. `"minecraft:keep_inventory"`).
    pub rules: BTreeMap<String, McGameRuleValue>,
    /// Unmodified raw NBT entries preserving unknown or complex rule tags verbatim.
    pub raw_nbt: BTreeMap<String, NbtTag>,
    /// Source descriptor string.
    pub source: String,
}

impl McGameRules {
    /// Safely reads `data/minecraft/game_rules.dat` in read-only mode.
    pub fn from_file(path: &Path, limits: &NbtLimits) -> McWorldResult<Self> {
        let meta = fs::symlink_metadata(path)
            .map_err(|e| McWorldError::Io(format!("stat {}: {e}", path.display())))?;
        if meta.file_type().is_symlink() {
            return Err(McWorldError::UnsafePath(format!(
                "refusing symlink game_rules file {}",
                path.display()
            )));
        }
        if meta.len() > MAX_GAME_RULES_FILE_BYTES {
            return Err(McWorldError::InvalidMetadata(format!(
                "game_rules.dat ({} bytes) exceeds limit {MAX_GAME_RULES_FILE_BYTES}",
                meta.len()
            )));
        }
        let bytes = fs::read(path)
            .map_err(|e| McWorldError::Io(format!("read {}: {e}", path.display())))?;
        Self::from_bytes(&bytes, "data/minecraft/game_rules.dat", limits)
    }

    /// Parses raw or compressed `game_rules.dat` bytes.
    pub fn from_bytes(bytes: &[u8], source: &str, limits: &NbtLimits) -> McWorldResult<Self> {
        let (_name, root) = read_nbt_auto(bytes, limits)?;
        let root_map = root.as_compound().ok_or_else(|| {
            McWorldError::InvalidMetadata("game_rules root is not compound".into())
        })?;
        // SavedData files wrap values inside `data`; handle direct root compounds too.
        let payload = root_map
            .get("data")
            .and_then(NbtTag::as_compound)
            .unwrap_or(root_map);
        let mut rules = BTreeMap::new();
        for (k, v) in payload {
            let parsed = match v {
                NbtTag::Byte(b) => McGameRuleValue::Bool(*b != 0),
                NbtTag::Int(i) => McGameRuleValue::Int(*i),
                NbtTag::Float(f) => McGameRuleValue::Float(f64::from(*f)),
                NbtTag::Double(d) => McGameRuleValue::Float(*d),
                NbtTag::String(s) => match s.as_str() {
                    "true" => McGameRuleValue::Bool(true),
                    "false" => McGameRuleValue::Bool(false),
                    other => other.parse::<i32>().map_or_else(
                        |_| McGameRuleValue::String(other.to_string()),
                        McGameRuleValue::Int,
                    ),
                },
                other => McGameRuleValue::UnsupportedTagType(other.type_id()),
            };
            rules.insert(k.clone(), parsed);
        }
        Ok(Self {
            rules,
            raw_nbt: payload.clone(),
            source: source.to_string(),
        })
    }
}

//! Minecraft Java Edition 26.3 chunk, section, palette, biome, and heightmap decoder.
//!
//! Handles:
//! - Canonical 26.3 block-state palette entries (`id` + optional `properties`, plus
//!   compact string form `"minecraft:stone"`).
//! - Legacy pre-26.3 block-state palette entries (`Name` + optional `Properties`).
//! - Non-spanning 64-bit word packing for `block_states` (min 4 bits, 4,096 entries),
//!   `biomes` (min 1 bit, 64 entries at `4×4×4`), and `Heightmaps` (9 bits, 256 entries).
//! - Conversion of any `16×16×16` section into [`crate::WorldChunk`] via deterministic
//!   [`BlockStateRegistry`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{ChunkCoord, VoxelId, WorldChunk, CHUNK_SIZE, CHUNK_VOLUME};

use super::extras::{McBlockEntity, McLightSection};
use super::loader::{McWorldError, McWorldResult};
use super::nbt::NbtTag;

/// Verified Minecraft Java Edition 26.3 ("Wilderness Bound") `DataVersion`.
pub const MINECRAFT_26_3_DATA_VERSION: i32 = 5023;
/// Number of biome cells in one `4×4×4` chunk section container.
pub const BIOME_SECTION_VOLUME: usize = 4 * 4 * 4;
/// Number of columns in a `16×16` chunk heightmap.
pub const HEIGHTMAP_COLUMNS: usize = CHUNK_SIZE * CHUNK_SIZE;
/// Bit width used for standard 26.x heightmap packing.
pub const HEIGHTMAP_BITS_PER_ENTRY: usize = 9;

/// Palette syntax detected while decoding a chunk's `block_states` container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChunkPaletteFormat {
    /// Canonical Minecraft 26.3 format (`id` / `properties` or compact string).
    Mc26_3,
    /// Legacy pre-26.3 format (`Name` / `Properties`).
    Legacy,
    /// Mixed entries observed within the same chunk.
    Mixed,
}

/// Decoded block state entry from a chunk palette.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockState {
    /// Namespaced block identifier (e.g. `"minecraft:stone"`).
    pub id: String,
    /// Optional block-state properties in deterministic sorted key order.
    pub properties: BTreeMap<String, String>,
}

impl BlockState {
    /// Returns true if this block state represents any air variant.
    pub fn is_air(&self) -> bool {
        matches!(
            self.id.as_str(),
            "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
        )
    }

    /// Formats the canonical string key (e.g. `"minecraft:oak_stairs[facing=north]"`).
    pub fn canonical_key(&self) -> String {
        if self.properties.is_empty() {
            return self.id.clone();
        }
        let mut out = String::with_capacity(self.id.len() + 32);
        out.push_str(&self.id);
        out.push('[');
        for (i, (k, v)) in self.properties.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(k);
            out.push('=');
            out.push_str(v);
        }
        out.push(']');
        out
    }
}

/// Deterministic registry assigning compact [`VoxelId`] handles to block IDs.
///
/// Air variants always map to `0`. Every newly registered non-air block ID receives
/// a stable sequential `VoxelId` (`1..=u16::MAX`).
#[derive(Debug, Clone)]
pub struct BlockStateRegistry {
    name_to_id: BTreeMap<String, VoxelId>,
    id_to_name: Vec<String>,
}

impl Default for BlockStateRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl BlockStateRegistry {
    /// Creates a registry pre-populated with air (`0`).
    pub fn new() -> Self {
        let mut name_to_id = BTreeMap::new();
        name_to_id.insert("minecraft:air".to_string(), 0);
        name_to_id.insert("minecraft:cave_air".to_string(), 0);
        name_to_id.insert("minecraft:void_air".to_string(), 0);
        Self {
            name_to_id,
            id_to_name: vec!["minecraft:air".to_string()],
        }
    }

    /// Looks up or registers a block ID, returning its compact [`VoxelId`].
    pub fn get_or_register(&mut self, block_id: &str) -> McWorldResult<VoxelId> {
        if let Some(&id) = self.name_to_id.get(block_id) {
            return Ok(id);
        }
        let next = u16::try_from(self.id_to_name.len()).map_err(|_| {
            McWorldError::InvalidChunk("BlockStateRegistry exceeded u16::MAX unique blocks".into())
        })?;
        self.id_to_name.push(block_id.to_string());
        self.name_to_id.insert(block_id.to_string(), next);
        Ok(next)
    }

    /// Resolves a [`VoxelId`] back to its registered block identifier.
    pub fn block_id(&self, voxel: VoxelId) -> Option<&str> {
        self.id_to_name.get(usize::from(voxel)).map(String::as_str)
    }

    /// Number of distinct non-air + air voxel slots registered.
    pub fn len(&self) -> usize {
        self.id_to_name.len()
    }

    /// Returns true if only air (`0`) is present.
    pub fn is_empty(&self) -> bool {
        self.id_to_name.len() <= 1
    }
}

/// Decoded `block_states` container for one `16×16×16` chunk section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McBlockSection {
    /// Block state palette referenced by `indices`.
    pub palette: Vec<BlockState>,
    /// Linearized palette indices (`4,096` entries, indexed `x + z * 16 + y * 256`).
    pub indices: Vec<u16>,
    /// Syntax detected across this section's palette entries.
    pub palette_format: ChunkPaletteFormat,
}

impl McBlockSection {
    /// Returns the [`BlockState`] at section-local `(x, y, z)`.
    pub fn block_at(&self, x: usize, y: usize, z: usize) -> McWorldResult<&BlockState> {
        if x >= CHUNK_SIZE || y >= CHUNK_SIZE || z >= CHUNK_SIZE {
            return Err(McWorldError::InvalidChunk(format!(
                "section coordinate ({x}, {y}, {z}) out of bounds"
            )));
        }
        let palette_idx =
            usize::from(self.indices[x + z * CHUNK_SIZE + y * CHUNK_SIZE * CHUNK_SIZE]);
        self.palette.get(palette_idx).ok_or_else(|| {
            McWorldError::InvalidChunk(format!(
                "palette index {palette_idx} out of bounds (len {})",
                self.palette.len()
            ))
        })
    }

    /// Converts this section into an [`crate::WorldChunk`] using `registry`.
    pub fn to_world_chunk(
        &self,
        coord: ChunkCoord,
        registry: &mut BlockStateRegistry,
    ) -> McWorldResult<WorldChunk> {
        let mut mapped_ids = Vec::with_capacity(self.palette.len());
        for state in &self.palette {
            mapped_ids.push(registry.get_or_register(&state.id)?);
        }
        let mut chunk = WorldChunk::empty(coord);
        for y in 0..CHUNK_SIZE {
            for z in 0..CHUNK_SIZE {
                for x in 0..CHUNK_SIZE {
                    let linear = x + z * CHUNK_SIZE + y * CHUNK_SIZE * CHUNK_SIZE;
                    let pal_idx = usize::from(self.indices[linear]);
                    let voxel = *mapped_ids.get(pal_idx).ok_or_else(|| {
                        McWorldError::InvalidChunk(format!("palette index {pal_idx} out of range"))
                    })?;
                    if voxel != 0 {
                        chunk
                            .set(x, y, z, voxel)
                            .map_err(|e| McWorldError::InvalidChunk(e.to_string()))?;
                    }
                }
            }
        }
        Ok(chunk)
    }
}

/// Decoded `biomes` container for one `4×4×4` chunk section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McBiomeSection {
    /// Namespaced biome identifiers (e.g. `"minecraft:dappled_forest"`).
    pub palette: Vec<String>,
    /// Linearized palette indices (`64` entries, indexed `x + z * 4 + y * 16`).
    pub indices: Vec<u16>,
}

impl McBiomeSection {
    /// Returns the biome ID at quarter-resolution cell `(qx, qy, qz)` (`0..4`).
    pub fn biome_at(&self, qx: usize, qy: usize, qz: usize) -> McWorldResult<&str> {
        if qx >= 4 || qy >= 4 || qz >= 4 {
            return Err(McWorldError::InvalidChunk(format!(
                "biome cell ({qx}, {qy}, {qz}) out of bounds"
            )));
        }
        let idx = usize::from(self.indices[qx + qz * 4 + qy * 16]);
        self.palette
            .get(idx)
            .map(String::as_str)
            .ok_or_else(|| McWorldError::InvalidChunk(format!("biome index {idx} out of range")))
    }
}

/// Decoded standard chunk heightmaps (raw non-negative offsets above world `min_y`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct McHeightmaps {
    /// Named heightmaps (e.g. `WORLD_SURFACE`, `MOTION_BLOCKING`, `OCEAN_FLOOR`).
    pub maps: BTreeMap<String, Vec<u16>>,
}

impl McHeightmaps {
    /// Returns world Y height at column `(x, z)` using `min_y` (default `-64` for Overworld).
    pub fn world_y(&self, name: &str, x: usize, z: usize, min_y: i32) -> Option<i32> {
        if x >= CHUNK_SIZE || z >= CHUNK_SIZE {
            return None;
        }
        let raw = *self.maps.get(name)?.get(x + z * CHUNK_SIZE)?;
        Some(min_y + i32::from(raw))
    }
}

/// Decoded vertical chunk section (`16×16×16`).
#[derive(Debug, Clone, PartialEq)]
pub struct McChunkSection {
    /// Section Y index (`y = section_y * 16`).
    pub section_y: i8,
    /// Block states container when present.
    pub block_states: Option<McBlockSection>,
    /// Biomes container when present.
    pub biomes: Option<McBiomeSection>,
    /// Preserved `BlockLight` 4-bit nibble array (`2,048` bytes) when present.
    pub block_light: Option<McLightSection>,
    /// Preserved `SkyLight` 4-bit nibble array (`2,048` bytes) when present.
    pub sky_light: Option<McLightSection>,
    /// Unrecognized section tags preserved verbatim.
    pub extra_nbt: BTreeMap<String, NbtTag>,
}

/// Decoded Minecraft Java Edition 26.3 chunk column.
#[derive(Debug, Clone, PartialEq)]
pub struct McChunk {
    /// Chunk `DataVersion` (`5023` for MC 26.3).
    pub data_version: i32,
    /// Chunk X coordinate (`xPos`).
    pub x_pos: i32,
    /// Lowest section Y coordinate (`yPos`, typically `-4` for Overworld).
    pub y_pos: i32,
    /// Chunk Z coordinate (`zPos`).
    pub z_pos: i32,
    /// Generation status string (e.g. `"minecraft:full"`).
    pub status: String,
    /// Decoded heightmap arrays.
    pub heightmaps: McHeightmaps,
    /// Decoded vertical sections keyed by `section_y` for deterministic ordering.
    pub sections: BTreeMap<i8, McChunkSection>,
    /// Decoded block entities (`block_entities`) preserving all raw fields.
    pub block_entities: Vec<McBlockEntity>,
    /// Unrecognized chunk root tags preserved verbatim.
    pub extra_nbt: BTreeMap<String, NbtTag>,
}

impl McChunk {
    /// Parses a chunk root NBT compound produced by [`crate::mc_world::McRegionFile::read_chunk_nbt`].
    pub fn from_nbt(root: &NbtTag) -> McWorldResult<Self> {
        let map = root
            .as_compound()
            .ok_or_else(|| McWorldError::InvalidChunk("chunk root is not TAG_Compound".into()))?;
        let data_version = map
            .get("DataVersion")
            .and_then(NbtTag::as_i32)
            .ok_or_else(|| McWorldError::InvalidChunk("chunk missing DataVersion".into()))?;
        let x_pos = map
            .get("xPos")
            .and_then(NbtTag::as_i32)
            .ok_or_else(|| McWorldError::InvalidChunk("chunk missing xPos".into()))?;
        let y_pos = map.get("yPos").and_then(NbtTag::as_i32).unwrap_or(-4);
        let z_pos = map
            .get("zPos")
            .and_then(NbtTag::as_i32)
            .ok_or_else(|| McWorldError::InvalidChunk("chunk missing zPos".into()))?;
        let status = map
            .get("Status")
            .and_then(NbtTag::as_str)
            .unwrap_or("minecraft:empty")
            .to_string();

        let heightmaps = decode_heightmaps(map.get("Heightmaps"))?;
        let mut sections = BTreeMap::new();
        if let Some(section_list) = map.get("sections").and_then(NbtTag::as_list) {
            for entry in section_list {
                let sec = decode_section(entry)?;
                sections.insert(sec.section_y, sec);
            }
        }

        let mut block_entities = Vec::new();
        if let Some(be_list) = map.get("block_entities").and_then(NbtTag::as_list) {
            for entry in be_list {
                block_entities.push(McBlockEntity::from_nbt(entry)?);
            }
        }

        let mut extra_nbt = BTreeMap::new();
        for (k, v) in map {
            if !matches!(
                k.as_str(),
                "DataVersion"
                    | "xPos"
                    | "yPos"
                    | "zPos"
                    | "Status"
                    | "Heightmaps"
                    | "sections"
                    | "block_entities"
            ) {
                extra_nbt.insert(k.clone(), v.clone());
            }
        }

        Ok(Self {
            data_version,
            x_pos,
            y_pos,
            z_pos,
            status,
            heightmaps,
            sections,
            block_entities,
            extra_nbt,
        })
    }

    /// Returns the chunk coordinate `(x_pos, z_pos)`.
    pub const fn coord(&self) -> ChunkCoord {
        ChunkCoord::new(self.x_pos, self.z_pos)
    }

    /// Converts a specific section Y into an [`crate::WorldChunk`].
    pub fn section_to_world_chunk(
        &self,
        section_y: i8,
        registry: &mut BlockStateRegistry,
    ) -> McWorldResult<Option<WorldChunk>> {
        let Some(section) = self.sections.get(&section_y) else {
            return Ok(None);
        };
        let Some(blocks) = section.block_states.as_ref() else {
            return Ok(Some(WorldChunk::empty(self.coord())));
        };
        Ok(Some(blocks.to_world_chunk(self.coord(), registry)?))
    }
}

/// Unpacks non-spanning bit-packed entries from 64-bit longs (Minecraft 1.16+ / 26.3 layout).
///
/// Entries never cross a 64-bit word boundary: each word stores `64 / bits_per_entry` values
/// starting from the least significant bits.
pub fn unpack_non_spanning_indices(
    longs: &[i64],
    bits_per_entry: usize,
    expected_count: usize,
) -> McWorldResult<Vec<u16>> {
    if bits_per_entry == 0 || bits_per_entry > 16 {
        return Err(McWorldError::InvalidChunk(format!(
            "unsupported bit width {bits_per_entry} (expected 1..=16)"
        )));
    }
    let values_per_long = 64 / bits_per_entry;
    let required_longs = expected_count.div_ceil(values_per_long);
    if longs.len() < required_longs {
        return Err(McWorldError::InvalidChunk(format!(
            "packed long array too short: got {}, need {required_longs} ({expected_count} entries @ {bits_per_entry} bits)",
            longs.len()
        )));
    }
    let mask = (1u64 << bits_per_entry) - 1;
    let mut out = Vec::with_capacity(expected_count);
    for idx in 0..expected_count {
        let word_idx = idx / values_per_long;
        let bit_offset = (idx % values_per_long) * bits_per_entry;
        let val = ((longs[word_idx] as u64) >> bit_offset) & mask;
        out.push(val as u16);
    }
    Ok(out)
}

fn bits_for_palette(palette_len: usize, min_bits: usize) -> usize {
    if palette_len <= 1 {
        return min_bits;
    }
    let needed = (usize::BITS - (palette_len - 1).leading_zeros()) as usize;
    needed.max(min_bits)
}

fn decode_section(tag: &NbtTag) -> McWorldResult<McChunkSection> {
    let map = tag
        .as_compound()
        .ok_or_else(|| McWorldError::InvalidChunk("section entry is not TAG_Compound".into()))?;
    let section_y = map
        .get("Y")
        .and_then(NbtTag::as_i8)
        .ok_or_else(|| McWorldError::InvalidChunk("section missing Y byte".into()))?;
    let block_states = match map.get("block_states") {
        Some(bs) => Some(decode_block_states(bs)?),
        None => None,
    };
    let biomes = match map.get("biomes") {
        Some(b) => Some(decode_biomes(b)?),
        None => None,
    };
    let block_light = match map.get("BlockLight") {
        Some(tag) => {
            let arr = tag.as_byte_array().ok_or_else(|| {
                McWorldError::InvalidChunk("BlockLight must be TAG_Byte_Array".into())
            })?;
            Some(McLightSection::from_i8_slice(arr, "BlockLight")?)
        }
        None => None,
    };
    let sky_light = match map.get("SkyLight") {
        Some(tag) => {
            let arr = tag.as_byte_array().ok_or_else(|| {
                McWorldError::InvalidChunk("SkyLight must be TAG_Byte_Array".into())
            })?;
            Some(McLightSection::from_i8_slice(arr, "SkyLight")?)
        }
        None => None,
    };
    let mut extra_nbt = BTreeMap::new();
    for (k, v) in map {
        if !matches!(
            k.as_str(),
            "Y" | "block_states" | "biomes" | "BlockLight" | "SkyLight"
        ) {
            extra_nbt.insert(k.clone(), v.clone());
        }
    }
    Ok(McChunkSection {
        section_y,
        block_states,
        biomes,
        block_light,
        sky_light,
        extra_nbt,
    })
}

fn decode_block_states(tag: &NbtTag) -> McWorldResult<McBlockSection> {
    let map = tag
        .as_compound()
        .ok_or_else(|| McWorldError::InvalidChunk("block_states is not TAG_Compound".into()))?;
    let raw_palette = map
        .get("palette")
        .and_then(NbtTag::as_list)
        .ok_or_else(|| McWorldError::InvalidChunk("block_states missing palette list".into()))?;
    if raw_palette.is_empty() {
        return Err(McWorldError::InvalidChunk(
            "block_states palette must contain at least one entry".into(),
        ));
    }

    let mut palette = Vec::with_capacity(raw_palette.len());
    let mut seen_26_3 = false;
    let mut seen_legacy = false;
    for item in raw_palette {
        let (state, fmt) = decode_palette_entry(item)?;
        match fmt {
            ChunkPaletteFormat::Mc26_3 => seen_26_3 = true,
            ChunkPaletteFormat::Legacy => seen_legacy = true,
            ChunkPaletteFormat::Mixed => {
                seen_26_3 = true;
                seen_legacy = true;
            }
        }
        palette.push(state);
    }

    let palette_format = match (seen_26_3, seen_legacy) {
        (true, true) => ChunkPaletteFormat::Mixed,
        (false, true) => ChunkPaletteFormat::Legacy,
        _ => ChunkPaletteFormat::Mc26_3,
    };

    let indices = if palette.len() == 1 {
        vec![0u16; CHUNK_VOLUME]
    } else {
        let longs = map
            .get("data")
            .and_then(NbtTag::as_long_array)
            .ok_or_else(|| {
                McWorldError::InvalidChunk(
                    "multi-entry block_states palette missing packed 'data' long array".into(),
                )
            })?;
        let bits = bits_for_palette(palette.len(), 4);
        let decoded = unpack_non_spanning_indices(longs, bits, CHUNK_VOLUME)?;
        for &idx in &decoded {
            if usize::from(idx) >= palette.len() {
                return Err(McWorldError::InvalidChunk(format!(
                    "decoded block palette index {idx} >= palette length {}",
                    palette.len()
                )));
            }
        }
        decoded
    };

    Ok(McBlockSection {
        palette,
        indices,
        palette_format,
    })
}

fn decode_palette_entry(item: &NbtTag) -> McWorldResult<(BlockState, ChunkPaletteFormat)> {
    // 26.3 compact default-state form: bare string block ID.
    if let Some(id) = item.as_str() {
        return Ok((
            BlockState {
                id: id.to_string(),
                properties: BTreeMap::new(),
            },
            ChunkPaletteFormat::Mc26_3,
        ));
    }
    let map = item.as_compound().ok_or_else(|| {
        McWorldError::InvalidChunk("palette entry must be string or compound".into())
    })?;

    let (id, props_tag, fmt) = if let Some(id) = map.get("id").and_then(NbtTag::as_str) {
        (
            id.to_string(),
            map.get("properties"),
            ChunkPaletteFormat::Mc26_3,
        )
    } else if let Some(name) = map.get("Name").and_then(NbtTag::as_str) {
        (
            name.to_string(),
            map.get("Properties"),
            ChunkPaletteFormat::Legacy,
        )
    } else {
        return Err(McWorldError::InvalidChunk(
            "palette entry missing both 'id' (26.3) and 'Name' (legacy)".into(),
        ));
    };

    let mut properties = BTreeMap::new();
    if let Some(p_map) = props_tag.and_then(NbtTag::as_compound) {
        for (k, v) in p_map {
            let val = v.as_str().ok_or_else(|| {
                McWorldError::InvalidChunk(format!("block property '{k}' must be TAG_String"))
            })?;
            properties.insert(k.clone(), val.to_string());
        }
    }

    Ok((BlockState { id, properties }, fmt))
}

fn decode_biomes(tag: &NbtTag) -> McWorldResult<McBiomeSection> {
    let map = tag
        .as_compound()
        .ok_or_else(|| McWorldError::InvalidChunk("biomes is not TAG_Compound".into()))?;
    let raw_palette = map
        .get("palette")
        .and_then(NbtTag::as_list)
        .ok_or_else(|| McWorldError::InvalidChunk("biomes missing palette list".into()))?;
    if raw_palette.is_empty() {
        return Err(McWorldError::InvalidChunk(
            "biomes palette must contain at least one entry".into(),
        ));
    }
    let mut palette = Vec::with_capacity(raw_palette.len());
    for entry in raw_palette {
        let biome_id = entry.as_str().ok_or_else(|| {
            McWorldError::InvalidChunk("biome palette entry must be string".into())
        })?;
        palette.push(biome_id.to_string());
    }
    let indices = if palette.len() == 1 {
        vec![0u16; BIOME_SECTION_VOLUME]
    } else {
        let longs = map
            .get("data")
            .and_then(NbtTag::as_long_array)
            .ok_or_else(|| {
                McWorldError::InvalidChunk("multi-entry biomes palette missing 'data'".into())
            })?;
        let bits = bits_for_palette(palette.len(), 1);
        let decoded = unpack_non_spanning_indices(longs, bits, BIOME_SECTION_VOLUME)?;
        for &idx in &decoded {
            if usize::from(idx) >= palette.len() {
                return Err(McWorldError::InvalidChunk(format!(
                    "decoded biome palette index {idx} >= palette length {}",
                    palette.len()
                )));
            }
        }
        decoded
    };
    Ok(McBiomeSection { palette, indices })
}

fn decode_heightmaps(tag: Option<&NbtTag>) -> McWorldResult<McHeightmaps> {
    let Some(map) = tag.and_then(NbtTag::as_compound) else {
        return Ok(McHeightmaps::default());
    };
    let mut maps = BTreeMap::new();
    for (name, val) in map {
        let Some(longs) = val.as_long_array() else {
            continue;
        };
        let unpacked =
            unpack_non_spanning_indices(longs, HEIGHTMAP_BITS_PER_ENTRY, HEIGHTMAP_COLUMNS)?;
        maps.insert(name.clone(), unpacked);
    }
    Ok(McHeightmaps { maps })
}

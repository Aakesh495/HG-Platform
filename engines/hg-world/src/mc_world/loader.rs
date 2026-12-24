//! Read-only Minecraft Java Edition 26.3 world loader integrated with [`crate::WorldEngine`].

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::WorldEngine;

use super::chunk::{BlockStateRegistry, ChunkPaletteFormat, McChunk};
use super::extras::{McEntityChunk, McGameRules, McPoiChunk};
use super::metadata::{McLevelMetadata, McWorldGenSettings};
use super::nbt::NbtLimits;
use super::region::McRegionFile;

/// Result alias for Minecraft 26.3 world compatibility operations.
pub type McWorldResult<T> = Result<T, McWorldError>;

/// Typed errors emitted by the Minecraft 26.3 world compatibility layer.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum McWorldError {
    /// Filesystem I/O failure.
    #[error("I/O error: {0}")]
    Io(String),
    /// Rejected symlink or path-traversal attempt.
    #[error("Unsafe world path rejected: {0}")]
    UnsafePath(String),
    /// Decompression error (corrupt gzip/zlib/lz4 stream).
    #[error("Decompression failed: {0}")]
    DecompressionFailed(String),
    /// Malformed NBT payload.
    #[error("Invalid NBT payload: {0}")]
    InvalidNbt(String),
    /// Configured NBT/decompression safety limit was exceeded.
    #[error("NBT safety limit exceeded: {0}")]
    NbtLimitExceeded(String),
    /// Malformed `.mca` region structure or sector bounds violation.
    #[error("Invalid region file: {0}")]
    InvalidRegion(String),
    /// Referenced external `.mcc` overflow chunk file could not be found.
    #[error("Missing external chunk file: {0}")]
    MissingExternalChunk(String),
    /// Unknown compression scheme ID.
    #[error("Unsupported compression: {0}")]
    UnsupportedCompression(String),
    /// Malformed `level.dat`, `world_gen_settings.dat`, or `game_rules.dat`.
    #[error("Invalid world metadata: {0}")]
    InvalidMetadata(String),
    /// Malformed chunk/section/palette/heightmap/light/entity/POI payload.
    #[error("Invalid chunk data: {0}")]
    InvalidChunk(String),
}

/// Parallel `.mca` region storage folders maintained per dimension in MC 26.1+ / 26.3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McRegionKind {
    /// Terrain chunks, palettes, biomes, heightmaps, lighting, and block entities (`region/`).
    Region,
    /// Dynamic entity records (`entities/`).
    Entities,
    /// Point of Interest spatial index (`poi/`).
    Poi,
}

impl McRegionKind {
    /// Subfolder name under the dimension directory.
    pub const fn folder_name(self) -> &'static str {
        match self {
            Self::Region => "region",
            Self::Entities => "entities",
            Self::Poi => "poi",
        }
    }
}

/// Supported built-in Minecraft dimensions under the 26.1+ / 26.3 namespaced layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McDimension {
    /// `dimensions/minecraft/overworld` (fallback legacy root).
    Overworld,
    /// `dimensions/minecraft/the_nether` (fallback legacy `DIM-1/`).
    TheNether,
    /// `dimensions/minecraft/the_end` (fallback legacy `DIM1/`).
    TheEnd,
}

impl McDimension {
    /// Returns the namespaced folder path relative to the world root in MC 26.1+ / 26.3.
    pub const fn namespaced_region_rel(self) -> &'static str {
        match self {
            Self::Overworld => "dimensions/minecraft/overworld/region",
            Self::TheNether => "dimensions/minecraft/the_nether/region",
            Self::TheEnd => "dimensions/minecraft/the_end/region",
        }
    }

    /// Returns the namespaced folder path for `kind` (`region`, `entities`, or `poi`).
    pub fn namespaced_kind_rel(self, kind: McRegionKind) -> String {
        let base = match self {
            Self::Overworld => "dimensions/minecraft/overworld",
            Self::TheNether => "dimensions/minecraft/the_nether",
            Self::TheEnd => "dimensions/minecraft/the_end",
        };
        format!("{base}/{}", kind.folder_name())
    }

    /// Returns the legacy pre-26.1 fallback folder path relative to the world root.
    pub const fn legacy_region_rel(self) -> &'static str {
        match self {
            Self::Overworld => "region",
            Self::TheNether => "DIM-1/region",
            Self::TheEnd => "DIM1/region",
        }
    }

    /// Returns the legacy pre-26.1 fallback folder path for `kind`.
    pub fn legacy_kind_rel(self, kind: McRegionKind) -> String {
        match self {
            Self::Overworld => kind.folder_name().to_string(),
            Self::TheNether => format!("DIM-1/{}", kind.folder_name()),
            Self::TheEnd => format!("DIM1/{}", kind.folder_name()),
        }
    }
}

/// Directory layout detected when opening a world save.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum McRegionLayout {
    /// Native 26.1+ / 26.3 `dimensions/minecraft/<dim>/<kind>/` layout.
    Namespaced26_3,
    /// Pre-26.1 legacy layout (`region/`, `DIM-1/region/`, `DIM1/region/`).
    Legacy,
    /// No region directory found.
    Missing,
}

/// Serializable diagnostics summary emitted by [`McWorldLoader`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McWorldDiagnostics {
    /// Detected `DataVersion` from `level.dat`.
    pub data_version: Option<i32>,
    /// True if `DataVersion == 5023` (Minecraft Java Edition 26.3).
    pub is_mc_26_3: bool,
    /// Detected region layout for the overworld.
    pub region_layout: McRegionLayout,
    /// Number of valid `.mca` region files discovered in `region/`.
    pub region_files_discovered: usize,
    /// True if `data/minecraft/game_rules.dat` was loaded.
    pub has_game_rules: bool,
    /// Number of terrain chunks successfully decoded.
    pub chunks_decoded: u64,
    /// Number of sections converted into [`crate::WorldChunk`].
    pub sections_loaded: u64,
    /// Number of ordinary entity records decoded from `entities/`.
    pub entities_decoded: u64,
    /// Number of POI sections decoded from `poi/`.
    pub poi_sections_decoded: u64,
    /// Number of chunk/region decode errors isolated and recorded.
    pub decode_errors: u64,
    /// Distinct block IDs registered inside [`BlockStateRegistry`].
    pub registered_block_ids: usize,
    /// Last palette format observed while decoding chunks.
    pub last_palette_format: Option<ChunkPaletteFormat>,
}

/// Read-only loader for Minecraft Java Edition 26.3 worlds.
///
/// Never opens source world files for writing, protecting existing user saves.
pub struct McWorldLoader {
    root: PathBuf,
    limits: NbtLimits,
    metadata: McLevelMetadata,
    world_gen: Option<McWorldGenSettings>,
    game_rules: Option<McGameRules>,
    block_registry: BlockStateRegistry,
    region_layout: McRegionLayout,
    chunks_decoded: u64,
    sections_loaded: u64,
    entities_decoded: u64,
    poi_sections_decoded: u64,
    decode_errors: u64,
    last_palette_format: Option<ChunkPaletteFormat>,
}

impl McWorldLoader {
    /// Opens a world directory read-only, rejecting symlinks and loading `level.dat`,
    /// `data/minecraft/world_gen_settings.dat`, and `data/minecraft/game_rules.dat` when present.
    pub fn open_readonly(world_root: &Path, limits: NbtLimits) -> McWorldResult<Self> {
        let meta = fs::symlink_metadata(world_root).map_err(|e| {
            McWorldError::Io(format!("stat world root {}: {e}", world_root.display()))
        })?;
        if meta.file_type().is_symlink() {
            return Err(McWorldError::UnsafePath(format!(
                "refusing symlink world root {}",
                world_root.display()
            )));
        }
        if !meta.is_dir() {
            return Err(McWorldError::InvalidMetadata(format!(
                "world root {} is not a directory",
                world_root.display()
            )));
        }

        let level_path = world_root.join("level.dat");
        let metadata = McLevelMetadata::from_file(&level_path, &limits)?;

        let split_wgs_path = world_root.join("data/minecraft/world_gen_settings.dat");
        let world_gen = if split_wgs_path.exists() {
            Some(McWorldGenSettings::from_file(&split_wgs_path, &limits)?)
        } else {
            None
        };

        let game_rules_path = world_root.join("data/minecraft/game_rules.dat");
        let game_rules = if game_rules_path.exists() {
            Some(McGameRules::from_file(&game_rules_path, &limits)?)
        } else {
            None
        };

        let (_, region_layout) =
            resolve_kind_dir(world_root, McDimension::Overworld, McRegionKind::Region);
        Ok(Self {
            root: world_root.to_path_buf(),
            limits,
            metadata,
            world_gen,
            game_rules,
            block_registry: BlockStateRegistry::new(),
            region_layout,
            chunks_decoded: 0,
            sections_loaded: 0,
            entities_decoded: 0,
            poi_sections_decoded: 0,
            decode_errors: 0,
            last_palette_format: None,
        })
    }

    /// Returns parsed `level.dat` metadata.
    pub fn metadata(&self) -> &McLevelMetadata {
        &self.metadata
    }

    /// Returns companion `data/minecraft/world_gen_settings.dat` if present.
    pub fn world_gen_settings(&self) -> Option<&McWorldGenSettings> {
        self.world_gen.as_ref()
    }

    /// Returns companion `data/minecraft/game_rules.dat` if present.
    pub fn game_rules(&self) -> Option<&McGameRules> {
        self.game_rules.as_ref()
    }

    /// Returns the block state registry mapping namespaced IDs to [`crate::VoxelId`].
    pub fn block_registry(&self) -> &BlockStateRegistry {
        &self.block_registry
    }

    /// Returns the detected overworld region layout.
    pub const fn region_layout(&self) -> McRegionLayout {
        self.region_layout
    }

    /// Lists valid `(region_x, region_z, path)` `.mca` files for `dimension` (`region/`).
    pub fn list_regions(&self, dimension: McDimension) -> McWorldResult<Vec<(i32, i32, PathBuf)>> {
        self.list_regions_of_kind(dimension, McRegionKind::Region)
    }

    /// Lists valid `(region_x, region_z, path)` `.mca` files for `dimension` and `kind`.
    pub fn list_regions_of_kind(
        &self,
        dimension: McDimension,
        kind: McRegionKind,
    ) -> McWorldResult<Vec<(i32, i32, PathBuf)>> {
        let (dir, _layout) = resolve_kind_dir(&self.root, dimension, kind);
        let Some(region_dir) = dir else {
            return Ok(Vec::new());
        };
        let dir_meta = fs::symlink_metadata(&region_dir)
            .map_err(|e| McWorldError::Io(format!("stat {}: {e}", region_dir.display())))?;
        if dir_meta.file_type().is_symlink() {
            return Err(McWorldError::UnsafePath(format!(
                "refusing symlink region directory {}",
                region_dir.display()
            )));
        }

        let mut out = Vec::new();
        for entry in fs::read_dir(&region_dir)
            .map_err(|e| McWorldError::Io(format!("read_dir {}: {e}", region_dir.display())))?
        {
            let entry = entry.map_err(|e| {
                McWorldError::Io(format!("dir entry {}: {e}", region_dir.display()))
            })?;
            let path = entry.path();
            let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some((rx, rz)) = McRegionFile::parse_region_filename(file_name) else {
                continue;
            };
            out.push((rx, rz, path));
        }
        out.sort_unstable_by_key(|&(rx, rz, _)| (rx, rz));
        Ok(out)
    }

    fn load_raw_chunk_nbt(
        &mut self,
        dimension: McDimension,
        kind: McRegionKind,
        chunk_x: i32,
        chunk_z: i32,
    ) -> McWorldResult<Option<super::nbt::NbtTag>> {
        let region_x = chunk_x.div_euclid(32);
        let region_z = chunk_z.div_euclid(32);
        let local_x = chunk_x.rem_euclid(32) as u8;
        let local_z = chunk_z.rem_euclid(32) as u8;

        let (dir, _) = resolve_kind_dir(&self.root, dimension, kind);
        let Some(region_dir) = dir else {
            return Ok(None);
        };
        let path = region_dir.join(format!("r.{region_x}.{region_z}.mca"));
        if !path.exists() {
            return Ok(None);
        }
        let region = match McRegionFile::open(region_x, region_z, &path) {
            Ok(r) => r,
            Err(e) => {
                self.decode_errors += 1;
                return Err(e);
            }
        };
        match region.read_chunk_nbt(local_x, local_z, &self.limits) {
            Ok(nbt) => Ok(nbt),
            Err(e) => {
                self.decode_errors += 1;
                Err(e)
            }
        }
    }

    /// Loads one terrain chunk from `region/r.<rx>.<rz>.mca` in `dimension`.
    pub fn load_chunk(
        &mut self,
        dimension: McDimension,
        chunk_x: i32,
        chunk_z: i32,
    ) -> McWorldResult<Option<McChunk>> {
        let Some(nbt) =
            self.load_raw_chunk_nbt(dimension, McRegionKind::Region, chunk_x, chunk_z)?
        else {
            return Ok(None);
        };
        let chunk = match McChunk::from_nbt(&nbt) {
            Ok(c) => c,
            Err(e) => {
                self.decode_errors += 1;
                return Err(e);
            }
        };
        for section in chunk.sections.values() {
            if let Some(bs) = section.block_states.as_ref() {
                self.last_palette_format = Some(bs.palette_format);
            }
        }
        self.chunks_decoded += 1;
        Ok(Some(chunk))
    }

    /// Loads one entity chunk from `entities/r.<rx>.<rz>.mca` in `dimension`.
    pub fn load_entity_chunk(
        &mut self,
        dimension: McDimension,
        chunk_x: i32,
        chunk_z: i32,
    ) -> McWorldResult<Option<McEntityChunk>> {
        let Some(nbt) =
            self.load_raw_chunk_nbt(dimension, McRegionKind::Entities, chunk_x, chunk_z)?
        else {
            return Ok(None);
        };
        let entity_chunk = match McEntityChunk::from_nbt(&nbt) {
            Ok(ec) => ec,
            Err(e) => {
                self.decode_errors += 1;
                return Err(e);
            }
        };
        self.entities_decoded += entity_chunk.entities.len() as u64;
        Ok(Some(entity_chunk))
    }

    /// Loads one POI chunk from `poi/r.<rx>.<rz>.mca` in `dimension`.
    pub fn load_poi_chunk(
        &mut self,
        dimension: McDimension,
        chunk_x: i32,
        chunk_z: i32,
    ) -> McWorldResult<Option<McPoiChunk>> {
        let Some(nbt) = self.load_raw_chunk_nbt(dimension, McRegionKind::Poi, chunk_x, chunk_z)?
        else {
            return Ok(None);
        };
        let poi_chunk = match McPoiChunk::from_nbt(&nbt) {
            Ok(pc) => pc,
            Err(e) => {
                self.decode_errors += 1;
                return Err(e);
            }
        };
        self.poi_sections_decoded += poi_chunk.sections.len() as u64;
        Ok(Some(poi_chunk))
    }

    /// Converts a specific vertical `section_y` of `chunk` into `world` (`hg_world::WorldEngine`).
    pub fn load_section_into_world(
        &mut self,
        chunk: &McChunk,
        section_y: i8,
        world: &mut WorldEngine,
    ) -> McWorldResult<bool> {
        let Some(world_chunk) =
            chunk.section_to_world_chunk(section_y, &mut self.block_registry)?
        else {
            return Ok(false);
        };
        world
            .insert_chunk(world_chunk)
            .map_err(|e| McWorldError::InvalidChunk(e.to_string()))?;
        self.sections_loaded += 1;
        Ok(true)
    }

    /// Returns a serializable diagnostics snapshot.
    pub fn diagnostics(&self, dimension: McDimension) -> McWorldDiagnostics {
        let region_files_discovered = self.list_regions(dimension).map_or(0, |r| r.len());
        McWorldDiagnostics {
            data_version: self.metadata.data_version,
            is_mc_26_3: self.metadata.is_mc_26_3,
            region_layout: self.region_layout,
            region_files_discovered,
            has_game_rules: self.game_rules.is_some(),
            chunks_decoded: self.chunks_decoded,
            sections_loaded: self.sections_loaded,
            entities_decoded: self.entities_decoded,
            poi_sections_decoded: self.poi_sections_decoded,
            decode_errors: self.decode_errors,
            registered_block_ids: self.block_registry.len(),
            last_palette_format: self.last_palette_format,
        }
    }
}

fn resolve_kind_dir(
    root: &Path,
    dimension: McDimension,
    kind: McRegionKind,
) -> (Option<PathBuf>, McRegionLayout) {
    let namespaced = root.join(dimension.namespaced_kind_rel(kind));
    if namespaced.is_dir() {
        return (Some(namespaced), McRegionLayout::Namespaced26_3);
    }
    let legacy = root.join(dimension.legacy_kind_rel(kind));
    if legacy.is_dir() {
        return (Some(legacy), McRegionLayout::Legacy);
    }
    (None, McRegionLayout::Missing)
}

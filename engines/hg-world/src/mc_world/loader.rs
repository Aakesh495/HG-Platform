//! Read-only Minecraft Java Edition 26.3 world loader integrated with [`crate::WorldEngine`].

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::WorldEngine;

use super::chunk::{BlockStateRegistry, ChunkPaletteFormat, McChunk};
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
    /// Decompression error (corrupt gzip/zlib stream).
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
    /// Valid compression marker that is not decoded in Phase 15 (e.g. LZ4, `.mcc`).
    #[error("Unsupported compression: {0}")]
    UnsupportedCompression(String),
    /// Malformed `level.dat` or `world_gen_settings.dat`.
    #[error("Invalid world metadata: {0}")]
    InvalidMetadata(String),
    /// Malformed chunk/section/palette/heightmap payload.
    #[error("Invalid chunk data: {0}")]
    InvalidChunk(String),
}

/// Supported built-in Minecraft dimensions under the 26.1+ / 26.3 namespaced layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McDimension {
    /// `dimensions/minecraft/overworld` (fallback legacy `region/`).
    Overworld,
    /// `dimensions/minecraft/the_nether` (fallback legacy `DIM-1/region/`).
    TheNether,
    /// `dimensions/minecraft/the_end` (fallback legacy `DIM1/region/`).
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

    /// Returns the legacy pre-26.1 fallback folder path relative to the world root.
    pub const fn legacy_region_rel(self) -> &'static str {
        match self {
            Self::Overworld => "region",
            Self::TheNether => "DIM-1/region",
            Self::TheEnd => "DIM1/region",
        }
    }
}

/// Directory layout detected when opening a world save.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum McRegionLayout {
    /// Native 26.1+ / 26.3 `dimensions/minecraft/<dim>/region/` layout.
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
    /// Number of valid `.mca` region files discovered.
    pub region_files_discovered: usize,
    /// Number of chunks successfully decoded.
    pub chunks_decoded: u64,
    /// Number of sections converted into [`crate::WorldChunk`].
    pub sections_loaded: u64,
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
    block_registry: BlockStateRegistry,
    region_layout: McRegionLayout,
    chunks_decoded: u64,
    sections_loaded: u64,
    decode_errors: u64,
    last_palette_format: Option<ChunkPaletteFormat>,
}

impl McWorldLoader {
    /// Opens a world directory read-only, rejecting symlinks and loading `level.dat`
    /// plus companion `data/minecraft/world_gen_settings.dat` when present.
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

        let (_, region_layout) = resolve_region_dir(world_root, McDimension::Overworld);
        Ok(Self {
            root: world_root.to_path_buf(),
            limits,
            metadata,
            world_gen,
            block_registry: BlockStateRegistry::new(),
            region_layout,
            chunks_decoded: 0,
            sections_loaded: 0,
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

    /// Returns the block state registry mapping namespaced IDs to [`crate::VoxelId`].
    pub fn block_registry(&self) -> &BlockStateRegistry {
        &self.block_registry
    }

    /// Returns the detected overworld region layout.
    pub const fn region_layout(&self) -> McRegionLayout {
        self.region_layout
    }

    /// Lists valid `(region_x, region_z, path)` `.mca` files for `dimension` in deterministic order.
    pub fn list_regions(&self, dimension: McDimension) -> McWorldResult<Vec<(i32, i32, PathBuf)>> {
        let (dir, _layout) = resolve_region_dir(&self.root, dimension);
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

    /// Loads one chunk from the region covering `(chunk_x, chunk_z)` in `dimension`.
    pub fn load_chunk(
        &mut self,
        dimension: McDimension,
        chunk_x: i32,
        chunk_z: i32,
    ) -> McWorldResult<Option<McChunk>> {
        let region_x = chunk_x.div_euclid(32);
        let region_z = chunk_z.div_euclid(32);
        let local_x = chunk_x.rem_euclid(32) as u8;
        let local_z = chunk_z.rem_euclid(32) as u8;

        let (dir, _) = resolve_region_dir(&self.root, dimension);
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
        let nbt = match region.read_chunk_nbt(local_x, local_z, &self.limits) {
            Ok(Some(n)) => n,
            Ok(None) => return Ok(None),
            Err(e) => {
                self.decode_errors += 1;
                return Err(e);
            }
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
            chunks_decoded: self.chunks_decoded,
            sections_loaded: self.sections_loaded,
            decode_errors: self.decode_errors,
            registered_block_ids: self.block_registry.len(),
            last_palette_format: self.last_palette_format,
        }
    }
}

fn resolve_region_dir(root: &Path, dimension: McDimension) -> (Option<PathBuf>, McRegionLayout) {
    let namespaced = root.join(dimension.namespaced_region_rel());
    if namespaced.is_dir() {
        return (Some(namespaced), McRegionLayout::Namespaced26_3);
    }
    let legacy = root.join(dimension.legacy_region_rel());
    if legacy.is_dir() {
        return (Some(legacy), McRegionLayout::Legacy);
    }
    (None, McRegionLayout::Missing)
}

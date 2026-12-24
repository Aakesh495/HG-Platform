//! # Minecraft Java Edition 26.3 World Compatibility Layer
//!
//! Pure-Rust, safe (`#![forbid(unsafe_code)]`), read-only-by-default loader for
//! Minecraft Java Edition 26.3 ("Wilderness Bound", `DataVersion = 5023`) worlds,
//! bridged into [`crate::WorldEngine`] and [`crate::WorldChunk`].
//!
//! ## Scope & Verified Format Constants
//! - Target version: Minecraft Java Edition **26.3** (`DataVersion = 5023`,
//!   data pack format `121.0`, resource pack format `97.1`, protocol `777`).
//! - Supports the 26.1+ / 26.3 namespaced dimension directory layout
//!   (`dimensions/minecraft/<dim>/region/r.<rx>.<rz>.mca`) with read-only fallback
//!   to legacy root `region/` for diagnostics/migration awareness.
//! - Supports `level.dat` (including `version_history`, `singleplayer_uuid`, and
//!   `difficulty_settings`) and companion `data/minecraft/world_gen_settings.dat`.
//! - Supports both 26.3 block-state palette entries (`id` / `properties` and compact
//!   string form) and pre-26.3 entries (`Name` / `Properties`).
//! - Never modifies source world files when opened via [`McWorldLoader`].
//!
//! ## Known Explicit Limitations
//! - LZ4 region compression (`compression = 4`) and external `.mcc` overflow chunks
//!   (`compression & 0x80 != 0`) are detected and rejected with explicit typed errors.
//! - Light sections (`BlockLight` / `SkyLight`), block entities, and entity NBT files
//!   are parsed only as raw/optional data when present and are not yet converted into
//!   engine runtime subsystems (documented as Phase 15 follow-on / Phase 16 scope).
//! - No proprietary Mojang assets, textures, or copyrighted worlds are bundled or used.

pub mod chunk;
pub mod loader;
pub mod metadata;
pub mod nbt;
pub mod region;

pub use chunk::{
    unpack_non_spanning_indices, BlockState, BlockStateRegistry, ChunkPaletteFormat,
    McBiomeSection, McBlockSection, McChunk, McChunkSection, McHeightmaps,
    MINECRAFT_26_3_DATA_VERSION,
};
pub use loader::{
    McDimension, McRegionLayout, McWorldDiagnostics, McWorldError, McWorldLoader, McWorldResult,
};
pub use metadata::{McDifficultySettings, McLevelMetadata, McWorldGenSettings};
pub use nbt::{
    decompress_bounded, read_nbt, read_nbt_auto, write_nbt, write_nbt_gzip, write_nbt_zlib,
    NbtCompression, NbtLimits, NbtTag,
};
pub use region::{McRegionCompression, McRegionEntry, McRegionFile, REGION_SECTOR_BYTES};

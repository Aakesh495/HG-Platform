//! # Minecraft Java Edition 26.3 World Compatibility Layer (Phase 15.1 Hardened)
//!
//! Pure-Rust, safe (`#![forbid(unsafe_code)]`), read-only-by-default loader for
//! Minecraft Java Edition 26.3 ("Wilderness Bound", `DataVersion = 5023`) worlds,
//! bridged into [`crate::WorldEngine`] and [`crate::WorldChunk`].
//!
//! ## Scope & Verified Format Constants
//! - Target version: Minecraft Java Edition **26.3** (`DataVersion = 5023`,
//!   data pack format `121.0`, resource pack format `97.1`, protocol `777`).
//! - Compression codecs supported: **GZip (`1`)**, **Zlib (`2`)**, **Uncompressed (`3`)**,
//!   and **`lz4-java` `LZ4Block` (`4`)**, plus external overflow files (`c.<cx>.<cz>.mcc`,
//!   flag bit `0x80`) resolved strictly inside the region folder.
//! - NBT strings support **Java Modified UTF-8** (embedded NUL `0xC0 0x80` and CESU-8
//!   surrogate pairs for supplementary Unicode scalars).
//! - Parallel 26.1+ / 26.3 namespaced dimension layout supported across all three region
//!   kinds: `region/`, `entities/`, and `poi/` (with legacy read-only fallback).
//! - Decodes stored `BlockLight`/`SkyLight` nibble arrays (`2,048` bytes each),
//!   `block_entities`, entity chunks, POI sections, `level.dat`,
//!   `data/minecraft/world_gen_settings.dat`, and `data/minecraft/game_rules.dat`.
//! - Unknown NBT tags and unrecognized block-entity / entity / POI / game-rule entries
//!   are preserved verbatim.
//! - Strictly **read-only**: source world files are never modified.
//!
//! ## Known Explicit Limitations
//! - No real Mojang-generated MC 26.3 world fixture is bundled in the public repo.
//!   All automated tests use deterministic synthetic fixtures.
//! - World writing (`.mca`, `level.dat`) remains deferred until full round-trip parity
//!   is independently verified against real worlds.
//! - Light propagation simulation and villager POI AI are out of scope (only stored data
//!   decoding and preservation are implemented here).

pub mod chunk;
pub mod extras;
pub mod loader;
pub mod lz4;
pub mod metadata;
pub mod nbt;
pub mod player;
pub mod region;
pub mod resource_pack;
pub mod validator;

pub use chunk::{
    unpack_non_spanning_indices, BlockState, BlockStateRegistry, ChunkPaletteFormat,
    McBiomeSection, McBlockSection, McChunk, McChunkSection, McHeightmaps,
    MINECRAFT_26_3_DATA_VERSION,
};
pub use extras::{
    McBlockEntity, McEntityChunk, McEntityRecord, McGameRuleValue, McGameRules, McLightSection,
    McPoiChunk, McPoiRecord, McPoiSection, LIGHT_SECTION_BYTES,
};
pub use loader::{
    McDimension, McRegionKind, McRegionLayout, McWorldDiagnostics, McWorldError, McWorldLoader,
    McWorldResult,
};
pub use lz4::{
    decompress_lz4_java_bounded, encode_lz4_java_raw_block, lz4_java_checksum, xxhash32,
};
pub use metadata::{McDifficultySettings, McLevelMetadata, McWorldGenSettings};
pub use nbt::{
    decode_modified_utf8, decompress_bounded, encode_modified_utf8, read_nbt, read_nbt_auto,
    write_nbt, write_nbt_gzip, write_nbt_zlib, NbtCompression, NbtLimits, NbtTag,
};
pub use player::{
    ChunkStreamTicket, McChunkStreamer, McPlayerController, McPlayerEntityState, McPlayerInput,
    McRenderChunk, McVisualBlockRegistry, MAX_PENDING_CHUNKS, PLAYER_EYE_HEIGHT, PLAYER_HALF_WIDTH,
    PLAYER_HEIGHT, UNKNOWN_BLOCK_VOXEL_ID,
};
pub use region::{McRegionCompression, McRegionEntry, McRegionFile, REGION_SECTOR_BYTES};
pub use resource_pack::{
    load_user_resource_pack, validate_pack_entry_path, LoadedResourcePack, McResourcePackReport,
    MAX_PACK_ENTRIES, MAX_PACK_FILE_BYTES, MAX_TEXTURE_DIM, MC_26_3_RESOURCE_PACK_MAJOR,
    PACK_ATLAS_BYTES, PACK_ATLAS_TILE_COUNT, PACK_TILE_SIZE, SUPPORTED_BLOCK_TEXTURES,
};
pub use validator::{validate_world_readonly, DimensionValidationSummary, WorldValidationReport};

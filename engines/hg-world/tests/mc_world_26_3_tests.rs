//! Deterministic synthetic test suite for Minecraft Java Edition 26.3 world compatibility.
//!
//! IMPORTANT: Zero copyrighted Mojang worlds, textures, or assets are bundled.
//! All fixtures are constructed synthetically in memory or inside isolated temp dirs
//! strictly from the verified MC 26.3 ("Wilderness Bound", DataVersion 5023) spec.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;

use flate2::write::{GzEncoder, ZlibEncoder};
use flate2::Compression;
use hg_world::mc_world::{
    decompress_bounded, read_nbt, read_nbt_auto, unpack_non_spanning_indices, write_nbt,
    write_nbt_gzip, write_nbt_zlib, BlockStateRegistry, ChunkPaletteFormat, McChunk, McDimension,
    McLevelMetadata, McRegionCompression, McRegionFile, McRegionLayout, McWorldError,
    McWorldGenSettings, McWorldLoader, NbtCompression, NbtLimits, NbtTag,
    MINECRAFT_26_3_DATA_VERSION, REGION_SECTOR_BYTES,
};
use hg_world::{ChunkCoord, WorldEngine, CHUNK_VOLUME};
use tempfile::TempDir;

fn compound(entries: Vec<(&str, NbtTag)>) -> NbtTag {
    let mut map = BTreeMap::new();
    for (k, v) in entries {
        map.insert(k.to_string(), v);
    }
    NbtTag::Compound(map)
}

/// Packs indices using Minecraft 1.16+ / 26.3 non-spanning 64-bit word packing.
fn pack_non_spanning(indices: &[u16], bits_per_entry: usize) -> Vec<i64> {
    let values_per_long = 64 / bits_per_entry;
    let num_longs = indices.len().div_ceil(values_per_long);
    let mut out = vec![0u64; num_longs];
    let mask = (1u64 << bits_per_entry) - 1;
    for (i, &val) in indices.iter().enumerate() {
        let word = i / values_per_long;
        let shift = (i % values_per_long) * bits_per_entry;
        out[word] |= (u64::from(val) & mask) << shift;
    }
    out.into_iter().map(|w| w as i64).collect()
}

/// Builds a valid synthetic `.mca` region buffer containing `(local_x, local_z, comp_id, payload)`.
fn build_region_bytes(chunks: &[(u8, u8, u8, Vec<u8>)]) -> Vec<u8> {
    let mut header = vec![0u8; REGION_SECTOR_BYTES * 2];
    let mut body = Vec::new();
    let mut next_sector: u32 = 2;

    for (lx, lz, comp_id, payload) in chunks {
        let slot = usize::from(*lx) + usize::from(*lz) * 32;
        let declared_len = (payload.len() + 1) as u32;
        let raw_chunk_len = 4 + 1 + payload.len();
        let sector_count = raw_chunk_len.div_ceil(REGION_SECTOR_BYTES) as u8;

        let loc_off = slot * 4;
        let off_bytes = next_sector.to_be_bytes();
        header[loc_off] = off_bytes[1];
        header[loc_off + 1] = off_bytes[2];
        header[loc_off + 2] = off_bytes[3];
        header[loc_off + 3] = sector_count;

        let ts_off = REGION_SECTOR_BYTES + slot * 4;
        header[ts_off..ts_off + 4].copy_from_slice(&1_790_000_000u32.to_be_bytes());

        let mut sector_buf = vec![0u8; usize::from(sector_count) * REGION_SECTOR_BYTES];
        sector_buf[0..4].copy_from_slice(&declared_len.to_be_bytes());
        sector_buf[4] = *comp_id;
        sector_buf[5..5 + payload.len()].copy_from_slice(payload);
        body.extend_from_slice(&sector_buf);
        next_sector += u32::from(sector_count);
    }

    header.extend_from_slice(&body);
    header
}

fn build_synthetic_26_3_chunk_nbt(cx: i32, cz: i32) -> NbtTag {
    // 18 palette entries forces 5-bit packing (12 entries per 64-bit word, non-spanning!).
    // NBT TAG_List is strictly homogeneous: use canonical 26.3 `id`/`properties` compounds here
    // and compact string form in `section_uniform` below.
    let mut palette = Vec::new();
    palette.push(compound(vec![(
        "id",
        NbtTag::String("minecraft:air".to_string()),
    )]));
    palette.push(compound(vec![
        ("id", NbtTag::String("minecraft:poplar_stairs".to_string())),
        (
            "properties",
            compound(vec![("facing", NbtTag::String("north".to_string()))]),
        ),
    ]));
    for i in 2..18 {
        palette.push(compound(vec![(
            "id",
            NbtTag::String(format!("minecraft:test_block_{i}")),
        )]));
    }

    let mut indices = vec![0u16; CHUNK_VOLUME];
    // Populate deterministic coordinates across 64-bit word boundaries (11, 12, 13, 255, 4095).
    indices[0] = 1; // (0,0,0) -> poplar_stairs
    indices[11] = 17; // last entry in word 0
    indices[12] = 16; // first entry in word 1 (proves non-spanning!)
    indices[13] = 2;
    indices[15 + 15 * 16 + 15 * 256] = 17; // (15,15,15)

    let packed_blocks = pack_non_spanning(&indices, 5);

    // 4×4×4 biomes with 3 entries (2 bits each).
    let mut biome_indices = vec![0u16; 64];
    biome_indices[0] = 1; // dappled_forest
    biome_indices[63] = 2; // plains
    let packed_biomes = pack_non_spanning(&biome_indices, 2);

    // 16×16 heightmap (9 bits each).
    let mut hm = vec![64u16; 256];
    hm[0] = 132; // world Y = -64 + 132 = 68
    let packed_hm = pack_non_spanning(&hm, 9);

    let section_0 = compound(vec![
        ("Y", NbtTag::Byte(0)),
        (
            "block_states",
            compound(vec![
                ("palette", NbtTag::List(palette)),
                ("data", NbtTag::LongArray(packed_blocks)),
            ]),
        ),
        (
            "biomes",
            compound(vec![
                (
                    "palette",
                    NbtTag::List(vec![
                        NbtTag::String("minecraft:meadow".into()),
                        NbtTag::String("minecraft:dappled_forest".into()),
                        NbtTag::String("minecraft:plains".into()),
                    ]),
                ),
                ("data", NbtTag::LongArray(packed_biomes)),
            ]),
        ),
    ]);

    let section_uniform = compound(vec![
        ("Y", NbtTag::Byte(1)),
        (
            "block_states",
            compound(vec![(
                "palette",
                NbtTag::List(vec![NbtTag::String("minecraft:stone".into())]),
            )]),
        ),
        (
            "biomes",
            compound(vec![(
                "palette",
                NbtTag::List(vec![NbtTag::String("minecraft:dappled_forest".into())]),
            )]),
        ),
    ]);

    compound(vec![
        ("DataVersion", NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)),
        ("xPos", NbtTag::Int(cx)),
        ("yPos", NbtTag::Int(-4)),
        ("zPos", NbtTag::Int(cz)),
        ("Status", NbtTag::String("minecraft:full".into())),
        (
            "Heightmaps",
            compound(vec![("WORLD_SURFACE", NbtTag::LongArray(packed_hm))]),
        ),
        ("sections", NbtTag::List(vec![section_0, section_uniform])),
    ])
}

#[test]
fn nbt_all_tags_roundtrip_and_compression_auto_detect() {
    let doc = compound(vec![
        ("byte", NbtTag::Byte(-42)),
        ("short", NbtTag::Short(12345)),
        ("int", NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)),
        ("long", NbtTag::Long(-9_000_000_000)),
        ("float", NbtTag::Float(3.25)),
        ("double", NbtTag::Double(-123.5)),
        ("bytes", NbtTag::ByteArray(vec![-1, 0, 1, 127])),
        ("string", NbtTag::String("minecraft:dappled_forest".into())),
        (
            "list",
            NbtTag::List(vec![NbtTag::Int(1), NbtTag::Int(2), NbtTag::Int(3)]),
        ),
        ("empty_list", NbtTag::List(vec![])),
        ("ints", NbtTag::IntArray(vec![10, -20, 30])),
        ("longs", NbtTag::LongArray(vec![1, -2, i64::MAX])),
    ]);
    let limits = NbtLimits::default();

    let raw = write_nbt("root", &doc).unwrap();
    let (name, parsed) = read_nbt(&raw, &limits).unwrap();
    assert_eq!(name, "root");
    assert_eq!(parsed, doc);

    let gz = write_nbt_gzip("", &doc).unwrap();
    let (_, parsed_gz) = read_nbt_auto(&gz, &limits).unwrap();
    assert_eq!(parsed_gz, doc);

    let zl = write_nbt_zlib("", &doc).unwrap();
    let (_, parsed_zl) = read_nbt_auto(&zl, &limits).unwrap();
    assert_eq!(parsed_zl, doc);
}

#[test]
fn nbt_rejects_bomb_deep_nesting_truncation_and_bad_root() {
    // Deep nesting exceeds max_depth.
    let mut nested = NbtTag::Int(1);
    for _ in 0..10 {
        nested = compound(vec![("n", nested)]);
    }
    let bytes = write_nbt("", &nested).unwrap();
    let tight = NbtLimits {
        max_depth: 5,
        ..NbtLimits::default()
    };
    assert!(matches!(
        read_nbt(&bytes, &tight),
        Err(McWorldError::NbtLimitExceeded(_))
    ));

    // Gzip bomb protection.
    let zeros = vec![0u8; 64 * 1024];
    let mut enc = GzEncoder::new(Vec::new(), Compression::best());
    enc.write_all(&zeros).unwrap();
    let compressed = enc.finish().unwrap();
    assert!(compressed.len() < 1024);
    assert!(matches!(
        decompress_bounded(&compressed, NbtCompression::GZip, 1024),
        Err(McWorldError::NbtLimitExceeded(_))
    ));

    // Truncated bytes and wrong root tag.
    assert!(matches!(
        read_nbt(&[10, 0, 5, b'a'], &NbtLimits::default()),
        Err(McWorldError::InvalidNbt(_))
    ));
    assert!(matches!(
        read_nbt(&[3, 0, 0, 0, 1], &NbtLimits::default()),
        Err(McWorldError::InvalidNbt(_))
    ));
}

#[test]
fn region_validates_bounds_overlaps_and_reports_unsupported_codecs() {
    let raw_nbt = write_nbt("", &build_synthetic_26_3_chunk_nbt(0, 0)).unwrap();
    let mut zenc = ZlibEncoder::new(Vec::new(), Compression::default());
    zenc.write_all(&raw_nbt).unwrap();
    let zpayload = zenc.finish().unwrap();

    // Valid zlib + gzip + uncompressed + LZ4 (4), external overflow (0x82), and unknown codec (99).
    let gz_payload = write_nbt_gzip("", &build_synthetic_26_3_chunk_nbt(1, 0)).unwrap();
    let lz4_payload = hg_world::mc_world::encode_lz4_java_raw_block(&raw_nbt).unwrap();
    let region_bytes = build_region_bytes(&[
        (0, 0, 2, zpayload),
        (1, 0, 1, gz_payload),
        (2, 0, 3, raw_nbt),
        (3, 0, 4, lz4_payload),
        (4, 0, 0x82, vec![0x00]),
        (5, 0, 99, vec![0x00]),
    ]);
    let region = McRegionFile::from_bytes(0, 0, region_bytes).unwrap();
    assert_eq!(region.present_count(), 6);

    assert_eq!(
        region.chunk_payload(0, 0).unwrap().unwrap().0,
        McRegionCompression::Zlib
    );
    assert!(region
        .read_chunk_nbt(0, 0, &NbtLimits::default())
        .unwrap()
        .is_some());
    assert!(region
        .read_chunk_nbt(1, 0, &NbtLimits::default())
        .unwrap()
        .is_some());
    assert!(region
        .read_chunk_nbt(2, 0, &NbtLimits::default())
        .unwrap()
        .is_some());
    assert!(region
        .read_chunk_nbt(3, 0, &NbtLimits::default())
        .unwrap()
        .is_some());
    assert!(matches!(
        region.read_chunk_nbt(4, 0, &NbtLimits::default()),
        Err(McWorldError::MissingExternalChunk(_))
    ));
    assert!(matches!(
        region.read_chunk_nbt(5, 0, &NbtLimits::default()),
        Err(McWorldError::UnsupportedCompression(_))
    ));

    // Truncated header rejected.
    assert!(matches!(
        McRegionFile::from_bytes(0, 0, vec![0u8; 4096]),
        Err(McWorldError::InvalidRegion(_))
    ));

    // Overlapping sectors rejected.
    let mut bad = vec![0u8; REGION_SECTOR_BYTES * 4];
    bad[0..4].copy_from_slice(&[0, 0, 2, 2]); // slot 0 -> sectors 2..4
    bad[4..8].copy_from_slice(&[0, 0, 3, 1]); // slot 1 -> sector 3..4 (overlap!)
    assert!(matches!(
        McRegionFile::from_bytes(0, 0, bad),
        Err(McWorldError::InvalidRegion(_))
    ));
}

#[test]
fn chunk_decoder_handles_26_3_non_spanning_bits_and_legacy_palette() {
    let nbt = build_synthetic_26_3_chunk_nbt(2, -1);
    let chunk = McChunk::from_nbt(&nbt).unwrap();
    assert_eq!(chunk.data_version, MINECRAFT_26_3_DATA_VERSION);
    assert_eq!(chunk.coord(), ChunkCoord::new(2, -1));
    assert_eq!(
        chunk.heightmaps.world_y("WORLD_SURFACE", 0, 0, -64),
        Some(68)
    );

    let sec0 = chunk.sections.get(&0).unwrap();
    let bs0 = sec0.block_states.as_ref().unwrap();
    assert_eq!(bs0.palette_format, ChunkPaletteFormat::Mc26_3);
    let stair = bs0.block_at(0, 0, 0).unwrap();
    assert_eq!(
        stair.canonical_key(),
        "minecraft:poplar_stairs[facing=north]"
    );
    assert_eq!(
        bs0.block_at(11, 0, 0).unwrap().id,
        "minecraft:test_block_17"
    );
    assert_eq!(
        bs0.block_at(12, 0, 0).unwrap().id,
        "minecraft:test_block_16"
    );
    assert_eq!(
        bs0.block_at(15, 15, 15).unwrap().id,
        "minecraft:test_block_17"
    );

    let biomes0 = sec0.biomes.as_ref().unwrap();
    assert_eq!(
        biomes0.biome_at(0, 0, 0).unwrap(),
        "minecraft:dappled_forest"
    );
    assert_eq!(biomes0.biome_at(3, 3, 3).unwrap(), "minecraft:plains");

    // Uniform single-entry section without `data`.
    let sec1 = chunk.sections.get(&1).unwrap();
    assert_eq!(
        sec1.block_states
            .as_ref()
            .unwrap()
            .block_at(7, 8, 9)
            .unwrap()
            .id,
        "minecraft:stone"
    );

    // Legacy `Name`/`Properties` palette compatibility check.
    let legacy_chunk_nbt = compound(vec![
        ("DataVersion", NbtTag::Int(3955)),
        ("xPos", NbtTag::Int(0)),
        ("zPos", NbtTag::Int(0)),
        (
            "sections",
            NbtTag::List(vec![compound(vec![
                ("Y", NbtTag::Byte(0)),
                (
                    "block_states",
                    compound(vec![(
                        "palette",
                        NbtTag::List(vec![compound(vec![
                            ("Name", NbtTag::String("minecraft:oak_log".into())),
                            (
                                "Properties",
                                compound(vec![("axis", NbtTag::String("y".into()))]),
                            ),
                        ])]),
                    )]),
                ),
            ])]),
        ),
    ]);
    let legacy = McChunk::from_nbt(&legacy_chunk_nbt).unwrap();
    assert_eq!(
        legacy.sections[&0]
            .block_states
            .as_ref()
            .unwrap()
            .palette_format,
        ChunkPaletteFormat::Legacy
    );

    // Short long array fails deterministically.
    assert!(matches!(
        unpack_non_spanning_indices(&[0i64; 1], 5, CHUNK_VOLUME),
        Err(McWorldError::InvalidChunk(_))
    ));
}

#[test]
fn full_mc_26_3_world_directory_loads_readonly_into_world_engine() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();

    // Write MC 26.3 level.dat (version_history, spawn, difficulty_settings, no inline WorldGenSettings).
    let level_dat = compound(vec![(
        "Data",
        compound(vec![
            ("LevelName", NbtTag::String("HG Synthetic 26.3".into())),
            ("DataVersion", NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)),
            (
                "Version",
                compound(vec![
                    ("Id", NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)),
                    ("Name", NbtTag::String("26.3".into())),
                    ("Snapshot", NbtTag::Byte(0)),
                ]),
            ),
            (
                "version_history",
                NbtTag::List(vec![
                    NbtTag::Int(4671),
                    NbtTag::Int(MINECRAFT_26_3_DATA_VERSION),
                ]),
            ),
            ("GameType", NbtTag::Int(0)),
            (
                "spawn",
                compound(vec![("pos", NbtTag::IntArray(vec![8, 70, -4]))]),
            ),
            ("singleplayer_uuid", NbtTag::IntArray(vec![1, 2, 3, 4])),
            (
                "difficulty_settings",
                compound(vec![
                    ("difficulty", NbtTag::String("normal".into())),
                    ("hardcore", NbtTag::Byte(0)),
                    ("locked", NbtTag::Byte(0)),
                ]),
            ),
        ]),
    )]);
    let level_bytes = write_nbt_gzip("", &level_dat).unwrap();
    fs::write(root.join("level.dat"), &level_bytes).unwrap();

    // Write companion 26.3 split data/minecraft/world_gen_settings.dat.
    let wgs_dir = root.join("data/minecraft");
    fs::create_dir_all(&wgs_dir).unwrap();
    let wgs_nbt = compound(vec![(
        "data",
        compound(vec![
            ("seed", NbtTag::Long(123_456_789_012_345)),
            ("generate_features", NbtTag::Byte(1)),
            ("bonus_chest", NbtTag::Byte(0)),
            (
                "dimensions",
                compound(vec![
                    ("minecraft:overworld", compound(vec![])),
                    ("minecraft:the_nether", compound(vec![])),
                ]),
            ),
        ]),
    )]);
    fs::write(
        wgs_dir.join("world_gen_settings.dat"),
        write_nbt_gzip("", &wgs_nbt).unwrap(),
    )
    .unwrap();

    // Write 26.3 namespaced region file: dimensions/minecraft/overworld/region/r.0.0.mca.
    let region_dir = root.join("dimensions/minecraft/overworld/region");
    fs::create_dir_all(&region_dir).unwrap();
    let chunk_raw = write_nbt("", &build_synthetic_26_3_chunk_nbt(0, 0)).unwrap();
    let mut zenc = ZlibEncoder::new(Vec::new(), Compression::default());
    zenc.write_all(&chunk_raw).unwrap();
    let region_path = region_dir.join("r.0.0.mca");
    let orig_region = build_region_bytes(&[(0, 0, 2, zenc.finish().unwrap())]);
    fs::write(&region_path, &orig_region).unwrap();

    // Open read-only and load section 0 into hg_world::WorldEngine.
    let mut loader = McWorldLoader::open_readonly(root, NbtLimits::default()).unwrap();
    assert!(loader.metadata().is_mc_26_3);
    assert_eq!(loader.metadata().data_version, Some(5023));
    assert_eq!(loader.metadata().version_history, vec![4671, 5023]);
    assert_eq!(loader.metadata().spawn_pos, Some([8, 70, -4]));
    assert!(!loader.metadata().has_inline_world_gen_settings);
    assert_eq!(loader.region_layout(), McRegionLayout::Namespaced26_3);

    let wgs = loader.world_gen_settings().unwrap();
    assert_eq!(wgs.seed, Some(123_456_789_012_345));
    assert_eq!(wgs.dimensions.len(), 2);

    let chunk = loader
        .load_chunk(McDimension::Overworld, 0, 0)
        .unwrap()
        .unwrap();
    let mut world = WorldEngine::new("mc_26_3_test");
    assert!(loader
        .load_section_into_world(&chunk, 0, &mut world)
        .unwrap());

    let loaded = world.chunk(ChunkCoord::new(0, 0)).unwrap();
    let id_at_origin = loaded.get(0, 0, 0).unwrap();
    assert_eq!(
        loader.block_registry().block_id(id_at_origin),
        Some("minecraft:poplar_stairs")
    );
    assert_eq!(loaded.solid_count(), 5);

    let diag = loader.diagnostics(McDimension::Overworld);
    assert_eq!(diag.chunks_decoded, 1);
    assert_eq!(diag.sections_loaded, 1);
    assert_eq!(diag.decode_errors, 0);
    assert_eq!(diag.region_files_discovered, 1);

    // Guarantee source files remain byte-for-byte untouched.
    assert_eq!(fs::read(root.join("level.dat")).unwrap(), level_bytes);
    assert_eq!(fs::read(&region_path).unwrap(), orig_region);

    // Sanity check standalone parser helpers.
    let meta = McLevelMetadata::from_bytes(&level_bytes, &NbtLimits::default()).unwrap();
    assert_eq!(meta.difficulty.unwrap().difficulty, "normal");
    let wgs_parsed = McWorldGenSettings::from_bytes(
        &fs::read(wgs_dir.join("world_gen_settings.dat")).unwrap(),
        "data/minecraft/world_gen_settings.dat",
        &NbtLimits::default(),
    )
    .unwrap();
    assert_eq!(wgs_parsed.bonus_chest, Some(false));

    let mut reg = BlockStateRegistry::new();
    let stone_id = reg.get_or_register("minecraft:stone").unwrap();
    assert_eq!(reg.get_or_register("minecraft:stone").unwrap(), stone_id);
    assert_eq!(reg.get_or_register("minecraft:cave_air").unwrap(), 0);
}

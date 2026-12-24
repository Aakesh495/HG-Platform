//! Phase 15.1 hardening tests covering:
//! - Java Modified UTF-8 (embedded NUL, CESU-8 surrogate pairs, invalid sequences)
//! - Pure-Rust `lz4-java` `LZ4Block` stream decoding (raw, compressed with overlap, bad checksum, bomb cap)
//! - External `.mcc` overflow chunk files (valid, missing, empty)
//! - Stored `BlockLight` / `SkyLight` 2,048-byte nibble arrays
//! - Block entities + unknown NBT tag preservation
//! - Entity region files, POI region files, and `data/minecraft/game_rules.dat`

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use hg_world::mc_world::{
    decode_modified_utf8, decompress_lz4_java_bounded, encode_lz4_java_raw_block,
    encode_modified_utf8, lz4_java_checksum, read_nbt, read_nbt_auto, write_nbt, write_nbt_gzip,
    McChunk, McDimension, McGameRuleValue, McLightSection, McRegionFile, McWorldError,
    McWorldLoader, NbtLimits, NbtTag, LIGHT_SECTION_BYTES, MINECRAFT_26_3_DATA_VERSION,
    REGION_SECTOR_BYTES,
};
use tempfile::TempDir;

fn compound(entries: Vec<(&str, NbtTag)>) -> NbtTag {
    let mut map = BTreeMap::new();
    for (k, v) in entries {
        map.insert(k.to_string(), v);
    }
    NbtTag::Compound(map)
}

fn build_region_bytes(chunks: &[(u8, u8, u8, Vec<u8>)]) -> Vec<u8> {
    let mut header = vec![0u8; REGION_SECTOR_BYTES * 2];
    let mut body = Vec::new();
    let mut next_sector: u32 = 2;

    for (lx, lz, comp_id, payload) in chunks {
        let slot = usize::from(*lx) + usize::from(*lz) * 32;
        let declared_len = (payload.len() + 1) as u32;
        let sector_count = (4 + 1 + payload.len()).div_ceil(REGION_SECTOR_BYTES) as u8;
        let off = next_sector.to_be_bytes();
        header[slot * 4..slot * 4 + 4].copy_from_slice(&[off[1], off[2], off[3], sector_count]);

        let mut buf = vec![0u8; usize::from(sector_count) * REGION_SECTOR_BYTES];
        buf[0..4].copy_from_slice(&declared_len.to_be_bytes());
        buf[4] = *comp_id;
        buf[5..5 + payload.len()].copy_from_slice(payload);
        body.extend_from_slice(&buf);
        next_sector += u32::from(sector_count);
    }
    header.extend_from_slice(&body);
    header
}

#[test]
fn modified_utf8_handles_embedded_nul_cesu8_surrogates_and_rejects_invalid() {
    let sample = "hi\0world 🌍 日本";
    let encoded = encode_modified_utf8(sample);
    // Verify embedded NUL uses 0xC0 0x80 rather than raw 0x00.
    assert!(encoded.windows(2).any(|w| w == [0xC0, 0x80]));
    assert!(!encoded.contains(&0x00));
    assert_eq!(decode_modified_utf8(&encoded).unwrap(), sample);

    // NBT round-trip carrying modified UTF-8 in both value and key.
    let doc = compound(vec![("key\0🌍", NbtTag::String(sample.to_string()))]);
    let raw = write_nbt("root\0", &doc).unwrap();
    let (rname, parsed) = read_nbt(&raw, &NbtLimits::default()).unwrap();
    assert_eq!(rname, "root\0");
    assert_eq!(parsed, doc);

    // Reject raw NUL, lone high surrogate, lone low surrogate, and overlong 2-byte ASCII.
    assert!(matches!(
        decode_modified_utf8(&[b'a', 0x00, b'b']),
        Err(McWorldError::InvalidNbt(_))
    ));
    assert!(matches!(
        decode_modified_utf8(&[0xED, 0xA0, 0xBD]),
        Err(McWorldError::InvalidNbt(_))
    ));
    assert!(matches!(
        decode_modified_utf8(&[0xED, 0xB0, 0x8D]),
        Err(McWorldError::InvalidNbt(_))
    ));
    assert!(matches!(
        decode_modified_utf8(&[0xC0, 0xAF]),
        Err(McWorldError::InvalidNbt(_))
    ));
}

#[test]
fn lz4_java_raw_and_compressed_blocks_roundtrip_and_checksum_bomb_rejection() {
    // 1. Raw LZ4Block stream round-trip + auto-detection.
    let doc = compound(vec![("hello", NbtTag::String("mc-26.3-lz4".into()))]);
    let nbt_bytes = write_nbt("", &doc).unwrap();
    let raw_stream = encode_lz4_java_raw_block(&nbt_bytes).unwrap();
    let (_, decoded_doc) = read_nbt_auto(&raw_stream, &NbtLimits::default()).unwrap();
    assert_eq!(decoded_doc, doc);

    // 2. Real LZ4-compressed block with overlapping RLE match: "ABC" (3) + match(off=1, len=9) -> "ABCCCCCCCCCC" (12).
    // Token: lit_len=3 (0x30) | (match_len-4)=5 (0x05) => 0x35; literals "ABC"; offset LE = 1.
    let expected = b"ABCCCCCCCCCC";
    let lz4_block = [0x35, b'A', b'B', b'C', 0x01, 0x00];
    let mut stream = Vec::new();
    stream.extend_from_slice(b"LZ4Block");
    stream.push(0x20 | 0x06); // LZ4 method
    stream.extend_from_slice(&(lz4_block.len() as u32).to_le_bytes());
    stream.extend_from_slice(&(expected.len() as u32).to_le_bytes());
    stream.extend_from_slice(&lz4_java_checksum(expected).to_le_bytes());
    stream.extend_from_slice(&lz4_block);

    assert_eq!(
        decompress_lz4_java_bounded(&stream, 1024).unwrap(),
        expected
    );

    // 3. Enforce max_bytes (bomb defense).
    assert!(matches!(
        decompress_lz4_java_bounded(&stream, 4),
        Err(McWorldError::NbtLimitExceeded(_))
    ));

    // 4. Reject corrupted XXHash32 checksum.
    let mut bad = stream.clone();
    bad[17] ^= 0xFF;
    assert!(matches!(
        decompress_lz4_java_bounded(&bad, 1024),
        Err(McWorldError::DecompressionFailed(_))
    ));
}

#[test]
fn external_mcc_chunk_loads_safely_and_rejects_missing_or_empty() {
    let tmp = TempDir::new().unwrap();
    let dir = tmp.path();

    // Region (1, -1) slot (2, 3) => chunk (34, -29) => "c.34.-29.mcc".
    let chunk_doc = compound(vec![
        ("DataVersion", NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)),
        ("xPos", NbtTag::Int(34)),
        ("zPos", NbtTag::Int(-29)),
    ]);
    let raw = write_nbt("", &chunk_doc).unwrap();
    let mut zenc = ZlibEncoder::new(Vec::new(), Compression::default());
    zenc.write_all(&raw).unwrap();
    let zbytes = zenc.finish().unwrap();

    let region_bytes = build_region_bytes(&[(2, 3, 0x82, vec![0])]);
    let mca_path = dir.join("r.1.-1.mca");
    fs::write(&mca_path, &region_bytes).unwrap();

    let region = McRegionFile::open(1, -1, &mca_path).unwrap();
    // Missing external file rejected cleanly.
    assert!(matches!(
        region.read_chunk_nbt(2, 3, &NbtLimits::default()),
        Err(McWorldError::MissingExternalChunk(_))
    ));

    // Empty external file rejected cleanly.
    let ext_path = dir.join("c.34.-29.mcc");
    fs::write(&ext_path, []).unwrap();
    assert!(matches!(
        region.read_chunk_nbt(2, 3, &NbtLimits::default()),
        Err(McWorldError::InvalidRegion(_))
    ));

    // Valid zlib-compressed external chunk decodes cleanly.
    fs::write(&ext_path, &zbytes).unwrap();
    let loaded = region
        .read_chunk_nbt(2, 3, &NbtLimits::default())
        .unwrap()
        .unwrap();
    assert_eq!(loaded, chunk_doc);
}

#[test]
fn lighting_nibble_arrays_preserve_exact_values_and_reject_bad_length() {
    let mut raw = vec![0i8; LIGHT_SECTION_BYTES];
    // Voxel index 0 => low nibble (0x0A = 10), index 1 => high nibble (0x05 = 5).
    raw[0] = ((5u8 << 4) | 10u8) as i8;
    let light = McLightSection::from_i8_slice(&raw, "BlockLight").unwrap();
    assert_eq!(light.level_at(0, 0, 0).unwrap(), 10);
    assert_eq!(light.level_at(1, 0, 0).unwrap(), 5);
    assert_eq!(light.raw_bytes().len(), LIGHT_SECTION_BYTES);

    assert!(matches!(
        McLightSection::from_i8_slice(&[0i8; 100], "SkyLight"),
        Err(McWorldError::InvalidChunk(_))
    ));
}

#[test]
fn block_entities_and_unknown_chunk_tags_are_preserved_losslessly() {
    let mut block_light = vec![0i8; LIGHT_SECTION_BYTES];
    block_light[0] = 0x37u8 as i8; // voxel (0,0,0)=7, (1,0,0)=3

    let chunk_nbt = compound(vec![
        ("DataVersion", NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)),
        ("xPos", NbtTag::Int(0)),
        ("zPos", NbtTag::Int(0)),
        ("future_custom_tag", NbtTag::String("preserve_me".into())),
        (
            "sections",
            NbtTag::List(vec![compound(vec![
                ("Y", NbtTag::Byte(0)),
                ("BlockLight", NbtTag::ByteArray(block_light)),
                ("section_extra", NbtTag::Int(77)),
            ])]),
        ),
        (
            "block_entities",
            NbtTag::List(vec![compound(vec![
                ("id", NbtTag::String("minecraft:custom_shrine".into())),
                ("x", NbtTag::Int(4)),
                ("y", NbtTag::Int(64)),
                ("z", NbtTag::Int(-2)),
                ("keepPacked", NbtTag::Byte(1)),
                ("mystery_field", NbtTag::Long(999_999)),
            ])]),
        ),
    ]);

    let chunk = McChunk::from_nbt(&chunk_nbt).unwrap();
    assert_eq!(
        chunk
            .extra_nbt
            .get("future_custom_tag")
            .and_then(NbtTag::as_str),
        Some("preserve_me")
    );
    let sec = &chunk.sections[&0];
    assert_eq!(
        sec.block_light.as_ref().unwrap().level_at(0, 0, 0).unwrap(),
        7
    );
    assert_eq!(
        sec.block_light.as_ref().unwrap().level_at(1, 0, 0).unwrap(),
        3
    );
    assert!(sec.sky_light.is_none()); // never fabricated when absent!
    assert_eq!(
        sec.extra_nbt.get("section_extra").and_then(NbtTag::as_i32),
        Some(77)
    );
    assert_eq!(chunk.block_entities.len(), 1);
    let be = &chunk.block_entities[0];
    assert_eq!(be.id, "minecraft:custom_shrine");
    assert!(be.keep_packed);
    assert_eq!(
        be.raw_nbt.get("mystery_field").and_then(NbtTag::as_i64),
        Some(999_999)
    );
}

#[test]
fn entity_poi_and_game_rules_load_readonly_across_26_3_layout() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();

    let level_dat = compound(vec![(
        "Data",
        compound(vec![
            ("LevelName", NbtTag::String("Phase 15.1 World".into())),
            ("DataVersion", NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)),
            ("future_level_flag", NbtTag::Byte(1)),
        ]),
    )]);
    fs::write(
        root.join("level.dat"),
        write_nbt_gzip("", &level_dat).unwrap(),
    )
    .unwrap();

    // data/minecraft/game_rules.dat
    let data_dir = root.join("data/minecraft");
    fs::create_dir_all(&data_dir).unwrap();
    let gr_nbt = compound(vec![(
        "data",
        compound(vec![
            ("minecraft:keep_inventory", NbtTag::Byte(1)),
            ("minecraft:random_tick_speed", NbtTag::Int(3)),
            (
                "minecraft:legacy_string_bool",
                NbtTag::String("false".into()),
            ),
            (
                "minecraft:unknown_list_rule",
                NbtTag::List(vec![NbtTag::Int(9)]),
            ),
        ]),
    )]);
    let gr_path = data_dir.join("game_rules.dat");
    let gr_bytes = write_nbt_gzip("", &gr_nbt).unwrap();
    fs::write(&gr_path, &gr_bytes).unwrap();

    // dimensions/minecraft/overworld/entities/r.0.0.mca (LZ4-encoded!)
    let ent_dir = root.join("dimensions/minecraft/overworld/entities");
    fs::create_dir_all(&ent_dir).unwrap();
    let ent_doc = compound(vec![
        ("DataVersion", NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)),
        ("Position", NbtTag::IntArray(vec![0, 0])),
        (
            "Entities",
            NbtTag::List(vec![compound(vec![
                ("id", NbtTag::String("minecraft:villager".into())),
                (
                    "Pos",
                    NbtTag::List(vec![
                        NbtTag::Double(1.5),
                        NbtTag::Double(64.0),
                        NbtTag::Double(-3.25),
                    ]),
                ),
                ("UUID", NbtTag::IntArray(vec![10, 20, 30, 40])),
                ("custom_tag", NbtTag::String("kept".into())),
            ])]),
        ),
    ]);
    let ent_lz4 = encode_lz4_java_raw_block(&write_nbt("", &ent_doc).unwrap()).unwrap();
    fs::write(
        ent_dir.join("r.0.0.mca"),
        build_region_bytes(&[(0, 0, 4, ent_lz4)]),
    )
    .unwrap();

    // dimensions/minecraft/overworld/poi/r.0.0.mca
    let poi_dir = root.join("dimensions/minecraft/overworld/poi");
    fs::create_dir_all(&poi_dir).unwrap();
    let poi_doc = compound(vec![
        ("DataVersion", NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)),
        (
            "Sections",
            compound(vec![(
                "4",
                compound(vec![
                    ("Valid", NbtTag::Byte(1)),
                    (
                        "Records",
                        NbtTag::List(vec![compound(vec![
                            ("pos", NbtTag::IntArray(vec![5, 65, 6])),
                            ("type", NbtTag::String("minecraft:home".into())),
                            ("free_tickets", NbtTag::Int(1)),
                        ])]),
                    ),
                ]),
            )]),
        ),
    ]);
    let poi_raw = write_nbt("", &poi_doc).unwrap();
    fs::write(
        poi_dir.join("r.0.0.mca"),
        build_region_bytes(&[(0, 0, 3, poi_raw)]),
    )
    .unwrap();

    let mut loader = McWorldLoader::open_readonly(root, NbtLimits::default()).unwrap();
    assert!(loader
        .metadata()
        .extra_nbt
        .contains_key("future_level_flag"));

    let gr = loader.game_rules().unwrap();
    assert_eq!(
        gr.rules.get("minecraft:keep_inventory"),
        Some(&McGameRuleValue::Bool(true))
    );
    assert_eq!(
        gr.rules.get("minecraft:random_tick_speed"),
        Some(&McGameRuleValue::Int(3))
    );
    assert_eq!(
        gr.rules.get("minecraft:legacy_string_bool"),
        Some(&McGameRuleValue::Bool(false))
    );
    assert_eq!(
        gr.rules.get("minecraft:unknown_list_rule"),
        Some(&McGameRuleValue::UnsupportedTagType(9))
    );
    assert!(gr.raw_nbt.contains_key("minecraft:unknown_list_rule"));

    let ec = loader
        .load_entity_chunk(McDimension::Overworld, 0, 0)
        .unwrap()
        .unwrap();
    assert_eq!(ec.position, [0, 0]);
    assert_eq!(ec.entities.len(), 1);
    assert_eq!(ec.entities[0].id, "minecraft:villager");
    assert_eq!(ec.entities[0].pos, Some([1.5, 64.0, -3.25]));
    assert_eq!(
        ec.entities[0]
            .raw_nbt
            .get("custom_tag")
            .and_then(NbtTag::as_str),
        Some("kept")
    );

    let pc = loader
        .load_poi_chunk(McDimension::Overworld, 0, 0)
        .unwrap()
        .unwrap();
    assert!(pc.sections[&4].valid);
    assert_eq!(pc.sections[&4].records[0].poi_type, "minecraft:home");
    assert_eq!(pc.sections[&4].records[0].free_tickets, 1);

    let diag = loader.diagnostics(McDimension::Overworld);
    assert!(diag.has_game_rules);
    assert_eq!(diag.entities_decoded, 1);
    assert_eq!(diag.poi_sections_decoded, 1);
    assert_eq!(diag.decode_errors, 0);

    // Guarantee source files remain byte-for-byte unmodified.
    assert_eq!(fs::read(&gr_path).unwrap(), gr_bytes);
}

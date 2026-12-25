//! Phase 16.1 deterministic tests covering:
//! - Safe user-supplied resource packs (directory & `.zip`, `pack.mcmeta`, MC 26.3 format `97`)
//! - Fallback texture preservation for missing & corrupt textures
//! - Path traversal, drive-prefix, backslash, NUL, and zip-slip rejection
//! - Read-only world validator across Overworld/Nether/End + SHA-256 pre/post integrity check

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use hg_world::mc_world::{
    load_user_resource_pack, validate_pack_entry_path, validate_world_readonly, write_nbt,
    write_nbt_gzip, McWorldError, NbtTag, MINECRAFT_26_3_DATA_VERSION, PACK_ATLAS_BYTES,
    REGION_SECTOR_BYTES,
};
use image::{ImageBuffer, Rgba};
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

fn compound(entries: Vec<(&str, NbtTag)>) -> NbtTag {
    let mut map = BTreeMap::new();
    for (k, v) in entries {
        map.insert(k.to_string(), v);
    }
    NbtTag::Compound(map)
}

fn encode_solid_png(r: u8, g: u8, b: u8) -> Vec<u8> {
    let img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::from_pixel(16, 16, Rgba([r, g, b, 255]));
    let mut cursor = std::io::Cursor::new(Vec::new());
    img.write_to(&mut cursor, image::ImageFormat::Png).unwrap();
    cursor.into_inner()
}

fn build_single_chunk_region(chunk: &NbtTag) -> Vec<u8> {
    let raw = write_nbt("", chunk).unwrap();
    let mut zenc = ZlibEncoder::new(Vec::new(), Compression::default());
    zenc.write_all(&raw).unwrap();
    let zbytes = zenc.finish().unwrap();

    let mut header = vec![0u8; REGION_SECTOR_BYTES * 2];
    let sector_count = (4 + 1 + zbytes.len()).div_ceil(REGION_SECTOR_BYTES) as u8;
    header[0..4].copy_from_slice(&[0, 0, 2, sector_count]);
    let mut buf = vec![0u8; usize::from(sector_count) * REGION_SECTOR_BYTES];
    buf[0..4].copy_from_slice(&((zbytes.len() + 1) as u32).to_be_bytes());
    buf[4] = 2;
    buf[5..5 + zbytes.len()].copy_from_slice(&zbytes);
    header.extend_from_slice(&buf);
    header
}

#[test]
fn resource_pack_rejects_traversal_drive_backslash_and_nul() {
    for bad in [
        "../secret.png",
        "assets/../../win.ini",
        "/etc/passwd",
        "C:Windows/system32",
        "assets\\minecraft\\stone.png",
        "assets/bad\0.png",
        "",
    ] {
        assert!(
            matches!(
                validate_pack_entry_path(bad),
                Err(McWorldError::UnsafePath(_))
            ),
            "expected UnsafePath for '{bad}'"
        );
    }
    assert!(validate_pack_entry_path("assets/minecraft/textures/block/stone.png").is_ok());
}

#[test]
fn resource_pack_directory_loads_valid_png_and_preserves_fallback() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("pack.mcmeta"),
        br#"{"pack":{"pack_format":97,"description":"HG Test Pack"}}"#,
    )
    .unwrap();
    let block_dir = root.join("assets/minecraft/textures/block");
    fs::create_dir_all(&block_dir).unwrap();
    fs::write(block_dir.join("stone.png"), encode_solid_png(12, 34, 56)).unwrap();

    let fallback = vec![200u8; PACK_ATLAS_BYTES];
    let loaded = load_user_resource_pack(root, &fallback).unwrap();
    assert_eq!(loaded.report.source_kind, "directory");
    assert_eq!(loaded.report.pack_format, Some(97));
    assert!(loaded.report.matches_mc_26_3_format);
    assert_eq!(loaded.report.description.as_deref(), Some("HG Test Pack"));
    assert_eq!(
        loaded.report.loaded_textures,
        vec!["assets/minecraft/textures/block/stone.png"]
    );
    assert!(!loaded.report.missing_textures.is_empty());

    // Stone tile is index 3 => x offset = 3 * 16 = 48 in 192px-wide atlas.
    let stone_off = (3 * 16) * 4;
    assert_eq!(
        &loaded.atlas_rgba[stone_off..stone_off + 4],
        &[12, 34, 56, 255]
    );
    // Missing tile (dirt = index 2) preserves fallback color 200.
    let dirt_off = (2 * 16) * 4;
    assert_eq!(
        &loaded.atlas_rgba[dirt_off..dirt_off + 4],
        &[200, 200, 200, 200]
    );
}

#[test]
fn resource_pack_zip_flags_zip_slip_and_corrupt_png_safely() {
    let tmp = TempDir::new().unwrap();
    let zip_path = tmp.path().join("test_pack.zip");
    {
        let file = File::create(&zip_path).unwrap();
        let mut zip = ZipWriter::new(file);
        let opts = SimpleFileOptions::default();
        zip.start_file("pack.mcmeta", opts).unwrap();
        zip.write_all(br#"{"pack":{"min_format":[97,1],"description":"Zip Pack"}}"#)
            .unwrap();
        zip.start_file("../escape.png", opts).unwrap();
        zip.write_all(b"evil").unwrap();
        zip.start_file("assets/minecraft/textures/block/dirt.png", opts)
            .unwrap();
        zip.write_all(&encode_solid_png(90, 60, 30)).unwrap();
        zip.start_file("assets/minecraft/textures/block/stone.png", opts)
            .unwrap();
        zip.write_all(b"not-a-valid-png").unwrap();
        zip.finish().unwrap();
    }

    let fallback = vec![150u8; PACK_ATLAS_BYTES];
    let loaded = load_user_resource_pack(&zip_path, &fallback).unwrap();
    assert_eq!(loaded.report.source_kind, "zip");
    assert!(loaded.report.matches_mc_26_3_format);
    assert_eq!(
        loaded.report.loaded_textures,
        vec!["assets/minecraft/textures/block/dirt.png"]
    );
    // Both zip-slip entry and corrupt stone.png must be explicitly reported.
    assert!(loaded
        .report
        .rejected_entries
        .iter()
        .any(|e| e.contains("../escape.png")));
    assert!(loaded
        .report
        .rejected_entries
        .iter()
        .any(|e| e.contains("stone.png")));
    // Corrupt stone keeps fallback.
    let stone_off = (3 * 16) * 4;
    assert_eq!(
        &loaded.atlas_rgba[stone_off..stone_off + 4],
        &[150, 150, 150, 150]
    );
}

#[test]
fn world_validator_checks_all_dimensions_and_proves_readonly_integrity() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();

    let level = compound(vec![(
        "Data",
        compound(vec![
            ("LevelName", NbtTag::String("Validation Fixture".into())),
            ("DataVersion", NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)),
            ("custom_future_key", NbtTag::Byte(1)),
        ]),
    )]);
    fs::write(root.join("level.dat"), write_nbt_gzip("", &level).unwrap()).unwrap();

    for dim in ["overworld", "the_nether", "the_end"] {
        let dir = root.join(format!("dimensions/minecraft/{dim}/region"));
        fs::create_dir_all(&dir).unwrap();
        let chunk = compound(vec![
            ("DataVersion", NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)),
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
                            NbtTag::List(vec![compound(vec![(
                                "id",
                                NbtTag::String("minecraft:unknown_test_block".into()),
                            )])]),
                        )]),
                    ),
                ])]),
            ),
        ]);
        fs::write(dir.join("r.0.0.mca"), build_single_chunk_region(&chunk)).unwrap();
    }

    let report = validate_world_readonly(root, 16).unwrap();
    assert!(report.is_mc_26_3);
    assert!(report.read_only_integrity_verified);
    assert_eq!(report.files_hashed, 4);
    assert_eq!(report.dimensions.len(), 3);
    assert!(report.dimensions.iter().all(|d| d.chunks_decoded == 1));
    assert!(report
        .unknown_block_ids
        .contains(&"minecraft:unknown_test_block".to_string()));
    assert!(report
        .unknown_level_tags
        .contains(&"custom_future_key".to_string()));
}

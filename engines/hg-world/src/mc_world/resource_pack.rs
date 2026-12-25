//! Safe, bounded user-supplied Minecraft Java Edition 26.3 resource-pack loader.
//!
//! Security & licensing guarantees:
//! - Never bundles, downloads, or redistributes copyrighted Mojang textures.
//! - Supports both directory packs and `.zip` packs supplied by the user.
//! - Enforces path-traversal rejection, symlink rejection, bounded entry counts,
//!   bounded uncompressed file sizes, and bounded PNG dimensions.
//! - Patches decoded `16×16` RGBA8 tiles cleanly over the existing procedural fallback
//!   atlas (`12` horizontal tiles = `192×16` RGBA8), reporting missing/rejected entries
//!   explicitly without crashing.

use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path};

use image::imageops::FilterType;
use image::GenericImageView;
use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use super::loader::{McWorldError, McWorldResult};

/// Verified Minecraft Java Edition 26.3 resource-pack format major version (`97.1`).
pub const MC_26_3_RESOURCE_PACK_MAJOR: i64 = 97;
/// Tile dimension matching `hg_graphics::TILE_SIZE`.
pub const PACK_TILE_SIZE: u32 = 16;
/// Tile count matching `hg_graphics::ATLAS_TILE_COUNT`.
pub const PACK_ATLAS_TILE_COUNT: u32 = 12;
/// Total atlas byte size (`192 × 16 × 4`).
pub const PACK_ATLAS_BYTES: usize =
    (PACK_TILE_SIZE * PACK_ATLAS_TILE_COUNT * PACK_TILE_SIZE * 4) as usize;
/// Maximum file size permitted for any single file inside a resource pack (`4 MiB`).
pub const MAX_PACK_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum ZIP entry count scanned from an untrusted archive.
pub const MAX_PACK_ENTRIES: usize = 10_000;
/// Maximum allowed PNG width or height to prevent decompression image bombs.
pub const MAX_TEXTURE_DIM: u32 = 1024;

/// Mapping from Minecraft block texture asset relative paths to `hg-graphics` atlas tile indices.
pub const SUPPORTED_BLOCK_TEXTURES: &[(u32, &str)] = &[
    (0, "assets/minecraft/textures/block/grass_block_top.png"),
    (1, "assets/minecraft/textures/block/grass_block_side.png"),
    (2, "assets/minecraft/textures/block/dirt.png"),
    (3, "assets/minecraft/textures/block/stone.png"),
    (4, "assets/minecraft/textures/block/oak_planks.png"),
    (5, "assets/minecraft/textures/block/glowstone.png"),
    (6, "assets/minecraft/textures/block/beacon.png"),
    (7, "assets/minecraft/textures/block/sandstone.png"),
    (8, "assets/minecraft/textures/block/water_still.png"),
    (9, "assets/minecraft/textures/block/oak_leaves.png"),
    (10, "assets/minecraft/textures/block/glass.png"),
];

/// Parsed metadata and diagnostics from loading a user-supplied resource pack.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McResourcePackReport {
    /// Source kind (`"directory"` or `"zip"`).
    pub source_kind: String,
    /// Declared `pack_format` (or `min_format`) from `pack.mcmeta`.
    pub pack_format: Option<i64>,
    /// True if `pack_format` matches MC 26.3 resource pack format (`97`).
    pub matches_mc_26_3_format: bool,
    /// Description string from `pack.mcmeta` when present.
    pub description: Option<String>,
    /// Tile texture paths successfully decoded and applied.
    pub loaded_textures: Vec<String>,
    /// Supported tile paths missing from the pack (kept as procedural fallback).
    pub missing_textures: Vec<String>,
    /// Rejected unsafe/oversized/malformed entries recorded explicitly.
    pub rejected_entries: Vec<String>,
}

/// Loaded resource-pack result carrying the patched atlas bytes and report.
#[derive(Debug, Clone)]
pub struct LoadedResourcePack {
    /// Patched `192×16` RGBA8 atlas bytes (fallback preserved for missing tiles).
    pub atlas_rgba: Vec<u8>,
    /// Diagnostics and format verification report.
    pub report: McResourcePackReport,
}

/// Validates a relative resource-pack entry path against traversal, absolute paths,
/// backslashes, and Windows drive prefixes.
pub fn validate_pack_entry_path(raw: &str) -> McWorldResult<String> {
    if raw.is_empty() || raw.contains('\0') || raw.contains('\\') || raw.starts_with('/') {
        return Err(McWorldError::UnsafePath(format!(
            "rejected unsafe resource-pack path '{raw}'"
        )));
    }
    if raw.len() >= 2 && raw.as_bytes()[1] == b':' {
        return Err(McWorldError::UnsafePath(format!(
            "rejected drive-prefixed resource-pack path '{raw}'"
        )));
    }
    for comp in Path::new(raw).components() {
        match comp {
            Component::Normal(_) => {}
            _ => {
                return Err(McWorldError::UnsafePath(format!(
                    "rejected traversal/non-normal resource-pack path '{raw}'"
                )));
            }
        }
    }
    Ok(raw.to_string())
}

/// Loads a user-supplied resource pack (directory or `.zip`) on top of `fallback_atlas`.
pub fn load_user_resource_pack(
    pack_path: &Path,
    fallback_atlas: &[u8],
) -> McWorldResult<LoadedResourcePack> {
    if fallback_atlas.len() != PACK_ATLAS_BYTES {
        return Err(McWorldError::InvalidMetadata(format!(
            "fallback atlas size {} != expected {PACK_ATLAS_BYTES}",
            fallback_atlas.len()
        )));
    }
    let meta = fs::symlink_metadata(pack_path)
        .map_err(|e| McWorldError::Io(format!("stat resource pack: {e}")))?;
    if meta.file_type().is_symlink() {
        return Err(McWorldError::UnsafePath(
            "refusing symlink resource pack path".into(),
        ));
    }
    if meta.is_dir() {
        load_from_directory(pack_path, fallback_atlas)
    } else if meta.is_file() {
        load_from_zip(pack_path, fallback_atlas)
    } else {
        Err(McWorldError::UnsafePath(
            "resource pack must be a regular file (.zip) or directory".into(),
        ))
    }
}

fn load_from_directory(root: &Path, fallback_atlas: &[u8]) -> McWorldResult<LoadedResourcePack> {
    let canon_root = root
        .canonicalize()
        .map_err(|e| McWorldError::Io(format!("canonicalize resource pack dir: {e}")))?;
    let mut atlas = fallback_atlas.to_vec();
    let mut rejected = Vec::new();
    let mut loaded = Vec::new();
    let mut missing = Vec::new();

    let mcmeta_bytes = read_dir_file_safe(&canon_root, "pack.mcmeta").ok();
    let (pack_format, description) = mcmeta_bytes
        .as_deref()
        .map(parse_pack_mcmeta)
        .unwrap_or((None, None));

    for &(tile_idx, rel) in SUPPORTED_BLOCK_TEXTURES {
        match read_dir_file_safe(&canon_root, rel) {
            Ok(bytes) => match patch_tile_png(&mut atlas, tile_idx, &bytes) {
                Ok(()) => loaded.push(rel.to_string()),
                Err(reason) => rejected.push(format!("{rel}: {reason}")),
            },
            Err(McWorldError::UnsafePath(msg)) => rejected.push(format!("{rel}: {msg}")),
            Err(_) => missing.push(rel.to_string()),
        }
    }

    Ok(LoadedResourcePack {
        atlas_rgba: atlas,
        report: McResourcePackReport {
            source_kind: "directory".to_string(),
            pack_format,
            matches_mc_26_3_format: pack_format == Some(MC_26_3_RESOURCE_PACK_MAJOR),
            description,
            loaded_textures: loaded,
            missing_textures: missing,
            rejected_entries: rejected,
        },
    })
}

fn load_from_zip(zip_path: &Path, fallback_atlas: &[u8]) -> McWorldResult<LoadedResourcePack> {
    let file = File::open(zip_path)
        .map_err(|e| McWorldError::Io(format!("open resource pack zip: {e}")))?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| McWorldError::InvalidMetadata(format!("invalid zip resource pack: {e}")))?;

    if archive.len() > MAX_PACK_ENTRIES {
        return Err(McWorldError::NbtLimitExceeded(format!(
            "resource pack zip has {} entries (limit {MAX_PACK_ENTRIES})",
            archive.len()
        )));
    }

    let mut atlas = fallback_atlas.to_vec();
    let mut rejected = Vec::new();
    let mut loaded = Vec::new();
    let mut missing = Vec::new();

    // Scan once for any unsafe path entries so zip-slip archives are explicitly flagged.
    for i in 0..archive.len() {
        if let Ok(entry) = archive.by_index(i) {
            match entry.name() {
                Ok(name) => {
                    if validate_pack_entry_path(&name).is_err() {
                        rejected.push(format!("unsafe zip entry: {name}"));
                    }
                }
                Err(_) => rejected.push(format!("invalid UTF-8 zip entry at index {i}")),
            }
        }
    }

    let mcmeta_bytes = read_zip_entry_safe(&mut archive, "pack.mcmeta").ok();
    let (pack_format, description) = mcmeta_bytes
        .as_deref()
        .map(parse_pack_mcmeta)
        .unwrap_or((None, None));

    for &(tile_idx, rel) in SUPPORTED_BLOCK_TEXTURES {
        match read_zip_entry_safe(&mut archive, rel) {
            Ok(bytes) => match patch_tile_png(&mut atlas, tile_idx, &bytes) {
                Ok(()) => loaded.push(rel.to_string()),
                Err(reason) => rejected.push(format!("{rel}: {reason}")),
            },
            Err(McWorldError::NbtLimitExceeded(msg)) | Err(McWorldError::UnsafePath(msg)) => {
                rejected.push(format!("{rel}: {msg}"))
            }
            Err(_) => missing.push(rel.to_string()),
        }
    }

    Ok(LoadedResourcePack {
        atlas_rgba: atlas,
        report: McResourcePackReport {
            source_kind: "zip".to_string(),
            pack_format,
            matches_mc_26_3_format: pack_format == Some(MC_26_3_RESOURCE_PACK_MAJOR),
            description,
            loaded_textures: loaded,
            missing_textures: missing,
            rejected_entries: rejected,
        },
    })
}

fn read_dir_file_safe(canon_root: &Path, rel: &str) -> McWorldResult<Vec<u8>> {
    let safe = validate_pack_entry_path(rel)?;
    let path = canon_root.join(&safe);
    let sym =
        fs::symlink_metadata(&path).map_err(|_| McWorldError::Io(format!("missing '{safe}'")))?;
    if sym.file_type().is_symlink() {
        return Err(McWorldError::UnsafePath("symlink forbidden".into()));
    }
    let canon = path
        .canonicalize()
        .map_err(|_| McWorldError::Io(format!("cannot canonicalize '{safe}'")))?;
    if !canon.starts_with(canon_root) || !canon.is_file() {
        return Err(McWorldError::UnsafePath("escapes pack root".into()));
    }
    if sym.len() > MAX_PACK_FILE_BYTES {
        return Err(McWorldError::NbtLimitExceeded("file too large".into()));
    }
    let mut out = Vec::new();
    File::open(&canon)
        .map_err(|e| McWorldError::Io(e.to_string()))?
        .take(MAX_PACK_FILE_BYTES.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|e| McWorldError::Io(e.to_string()))?;
    if out.len() as u64 > MAX_PACK_FILE_BYTES {
        return Err(McWorldError::NbtLimitExceeded(
            "file grew past limit".into(),
        ));
    }
    Ok(out)
}

fn read_zip_entry_safe(archive: &mut ZipArchive<File>, rel: &str) -> McWorldResult<Vec<u8>> {
    let safe = validate_pack_entry_path(rel)?;
    let entry = archive
        .by_name(&safe)
        .map_err(|_| McWorldError::Io(format!("missing '{safe}'")))?;
    if entry.size() > MAX_PACK_FILE_BYTES {
        return Err(McWorldError::NbtLimitExceeded("zip entry too large".into()));
    }
    let mut out = Vec::new();
    entry
        .take(MAX_PACK_FILE_BYTES.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|e| McWorldError::Io(e.to_string()))?;
    if out.len() as u64 > MAX_PACK_FILE_BYTES {
        return Err(McWorldError::NbtLimitExceeded(
            "zip entry grew past limit".into(),
        ));
    }
    Ok(out)
}

fn parse_pack_mcmeta(bytes: &[u8]) -> (Option<i64>, Option<String>) {
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return (None, None);
    };
    let Some(pack) = val.get("pack").and_then(|p| p.as_object()) else {
        return (None, None);
    };
    let fmt = pack
        .get("pack_format")
        .and_then(|v| v.as_i64())
        .or_else(|| {
            pack.get("min_format").and_then(|v| {
                v.as_i64().or_else(|| {
                    v.as_array()
                        .and_then(|a| a.first())
                        .and_then(|x| x.as_i64())
                })
            })
        });
    let desc = pack
        .get("description")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    (fmt, desc)
}

fn patch_tile_png(atlas: &mut [u8], tile_idx: u32, png_bytes: &[u8]) -> Result<(), String> {
    let img = image::load_from_memory(png_bytes).map_err(|e| format!("decode png: {e}"))?;
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || w > MAX_TEXTURE_DIM || h > MAX_TEXTURE_DIM {
        return Err(format!("invalid texture dimensions {w}x{h}"));
    }
    // Crop top square frame for animated vertical strip textures (e.g. water_still.png).
    let square = if h > w && h.is_multiple_of(w) {
        img.crop_imm(0, 0, w, w)
    } else {
        img
    };
    let tile = square
        .resize_exact(PACK_TILE_SIZE, PACK_TILE_SIZE, FilterType::Nearest)
        .to_rgba8();
    let atlas_w = PACK_TILE_SIZE * PACK_ATLAS_TILE_COUNT;
    for y in 0..PACK_TILE_SIZE {
        for x in 0..PACK_TILE_SIZE {
            let px = tile.get_pixel(x, y);
            let off = ((y * atlas_w + tile_idx * PACK_TILE_SIZE + x) * 4) as usize;
            atlas[off..off + 4].copy_from_slice(&px.0);
        }
    }
    Ok(())
}

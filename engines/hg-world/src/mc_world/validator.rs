//! Read-only integrity & compatibility validator for real or synthetic MC 26.3 worlds.
//!
//! Computes SHA-256 digests of every file under the world directory before and after
//! scanning to prove zero bytes are modified, while never including absolute personal
//! filesystem paths inside the returned report.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::loader::{McDimension, McRegionKind, McRegionLayout, McWorldLoader, McWorldResult};
use super::nbt::NbtLimits;
use super::player::McVisualBlockRegistry;
use super::region::{McRegionCompression, McRegionFile};

/// Per-dimension compatibility summary recorded by [`validate_world_readonly`].
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DimensionValidationSummary {
    /// Dimension identifier (`"overworld"`, `"the_nether"`, `"the_end"`).
    pub dimension: String,
    /// Number of `.mca` region files scanned in `region/`.
    pub region_files: usize,
    /// Number of `.mca` files scanned in `entities/`.
    pub entity_files: usize,
    /// Number of `.mca` files scanned in `poi/`.
    pub poi_files: usize,
    /// Terrain chunks successfully decoded.
    pub chunks_decoded: usize,
    /// Sections containing `BlockLight` nibble arrays.
    pub block_light_sections: usize,
    /// Sections containing `SkyLight` nibble arrays.
    pub sky_light_sections: usize,
    /// Total block entities decoded.
    pub block_entities_decoded: usize,
    /// Total ordinary entities decoded from `entities/`.
    pub entities_decoded: usize,
    /// Total POI sections decoded from `poi/`.
    pub poi_sections_decoded: usize,
    /// Chunks encoded with LZ4 (`compression = 4`).
    pub lz4_chunks_seen: usize,
    /// Chunks referencing external `.mcc` overflow files (`0x80` bit).
    pub external_mcc_chunks_seen: usize,
    /// Distinct errors encountered and isolated (capped at 64 entries).
    pub errors: Vec<String>,
}

/// Complete redacted read-only validation report for a Minecraft 26.3 world.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldValidationReport {
    /// World name from `level.dat`.
    pub level_name: String,
    /// Detected `DataVersion` (`5023` = Minecraft Java Edition 26.3).
    pub data_version: Option<i32>,
    /// True if `DataVersion == 5023`.
    pub is_mc_26_3: bool,
    /// Detected version display name if present.
    pub version_name: Option<String>,
    /// Prior data versions recorded in `version_history`.
    pub version_history: Vec<i32>,
    /// Detected Overworld directory layout.
    pub region_layout: McRegionLayout,
    /// True if `data/minecraft/world_gen_settings.dat` parsed cleanly.
    pub has_world_gen_settings: bool,
    /// True if `data/minecraft/game_rules.dat` parsed cleanly.
    pub has_game_rules: bool,
    /// Per-dimension summaries across Overworld, Nether, and End.
    pub dimensions: Vec<DimensionValidationSummary>,
    /// Distinct unknown block IDs observed (mapped to diagnostic sentinel `11`).
    pub unknown_block_ids: Vec<String>,
    /// Distinct unknown top-level `level.dat` tags preserved.
    pub unknown_level_tags: Vec<String>,
    /// Total files hashed before and after validation.
    pub files_hashed: usize,
    /// True iff every single file SHA-256 digest matched before and after loading.
    pub read_only_integrity_verified: bool,
}

/// Validates a world directory read-only, capping decoded chunks per region (`max_chunks_per_region`)
/// so huge real-world saves remain bounded and responsive.
pub fn validate_world_readonly(
    world_root: &Path,
    max_chunks_per_region: usize,
) -> McWorldResult<WorldValidationReport> {
    let pre_hashes = hash_tree_relative(world_root)?;
    let limits = NbtLimits::default();
    let mut loader = McWorldLoader::open_readonly(world_root, limits)?;
    let mut visual_reg = McVisualBlockRegistry::new();
    let mut unknown_level_tags: Vec<String> = loader.metadata().extra_nbt.keys().cloned().collect();
    unknown_level_tags.sort();

    let mut dim_summaries = Vec::new();
    for (dim, name) in [
        (McDimension::Overworld, "overworld"),
        (McDimension::TheNether, "the_nether"),
        (McDimension::TheEnd, "the_end"),
    ] {
        let mut summary = DimensionValidationSummary {
            dimension: name.to_string(),
            ..Default::default()
        };

        let regions = loader.list_regions_of_kind(dim, McRegionKind::Region)?;
        let entities = loader.list_regions_of_kind(dim, McRegionKind::Entities)?;
        let pois = loader.list_regions_of_kind(dim, McRegionKind::Poi)?;
        summary.region_files = regions.len();
        summary.entity_files = entities.len();
        summary.poi_files = pois.len();

        for (rx, rz, path) in regions {
            let region = match McRegionFile::open(rx, rz, &path) {
                Ok(r) => r,
                Err(e) => {
                    push_err(&mut summary.errors, format!("region r.{rx}.{rz}: {e}"));
                    continue;
                }
            };
            for entry in region.present_entries().take(max_chunks_per_region) {
                if let Ok(Some((comp, _))) = region.chunk_payload(entry.local_x, entry.local_z) {
                    match comp {
                        McRegionCompression::Lz4 => summary.lz4_chunks_seen += 1,
                        McRegionCompression::ExternalOverflow(_) => {
                            summary.external_mcc_chunks_seen += 1;
                        }
                        _ => {}
                    }
                }
                let cx = rx * 32 + i32::from(entry.local_x);
                let cz = rz * 32 + i32::from(entry.local_z);
                match loader.load_chunk(dim, cx, cz) {
                    Ok(Some(chunk)) => {
                        summary.chunks_decoded += 1;
                        summary.block_entities_decoded += chunk.block_entities.len();
                        for sec in chunk.sections.values() {
                            if sec.block_light.is_some() {
                                summary.block_light_sections += 1;
                            }
                            if sec.sky_light.is_some() {
                                summary.sky_light_sections += 1;
                            }
                            if let Some(bs) = sec.block_states.as_ref() {
                                for st in &bs.palette {
                                    let _ = visual_reg.resolve_visual_id(st);
                                }
                            }
                        }
                    }
                    Ok(None) => {}
                    Err(e) => push_err(&mut summary.errors, format!("chunk ({cx},{cz}): {e}")),
                }
            }
        }

        for (rx, rz, path) in entities {
            if let Ok(region) = McRegionFile::open(rx, rz, &path) {
                for entry in region.present_entries().take(max_chunks_per_region) {
                    let cx = rx * 32 + i32::from(entry.local_x);
                    let cz = rz * 32 + i32::from(entry.local_z);
                    match loader.load_entity_chunk(dim, cx, cz) {
                        Ok(Some(ec)) => summary.entities_decoded += ec.entities.len(),
                        Ok(None) => {}
                        Err(e) => push_err(&mut summary.errors, format!("entity ({cx},{cz}): {e}")),
                    }
                }
            }
        }

        for (rx, rz, path) in pois {
            if let Ok(region) = McRegionFile::open(rx, rz, &path) {
                for entry in region.present_entries().take(max_chunks_per_region) {
                    let cx = rx * 32 + i32::from(entry.local_x);
                    let cz = rz * 32 + i32::from(entry.local_z);
                    match loader.load_poi_chunk(dim, cx, cz) {
                        Ok(Some(pc)) => summary.poi_sections_decoded += pc.sections.len(),
                        Ok(None) => {}
                        Err(e) => push_err(&mut summary.errors, format!("poi ({cx},{cz}): {e}")),
                    }
                }
            }
        }

        dim_summaries.push(summary);
    }

    let post_hashes = hash_tree_relative(world_root)?;
    let intact = pre_hashes == post_hashes;
    let unknown_block_ids: BTreeSet<String> = visual_reg.unknown_blocks().clone();

    Ok(WorldValidationReport {
        level_name: loader.metadata().level_name.clone(),
        data_version: loader.metadata().data_version,
        is_mc_26_3: loader.metadata().is_mc_26_3,
        version_name: loader.metadata().version_name.clone(),
        version_history: loader.metadata().version_history.clone(),
        region_layout: loader.region_layout(),
        has_world_gen_settings: loader.world_gen_settings().is_some(),
        has_game_rules: loader.game_rules().is_some(),
        dimensions: dim_summaries,
        unknown_block_ids: unknown_block_ids.into_iter().collect(),
        unknown_level_tags,
        files_hashed: pre_hashes.len(),
        read_only_integrity_verified: intact,
    })
}

fn push_err(out: &mut Vec<String>, msg: String) {
    if out.len() < 64 {
        out.push(msg);
    }
}

fn hash_tree_relative(root: &Path) -> McWorldResult<BTreeMap<String, [u8; 32]>> {
    let mut map = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                stack.push(path);
            } else if meta.is_file() {
                if let Ok(rel) = path.strip_prefix(root) {
                    if let Ok(mut file) = File::open(&path) {
                        let mut hasher = Sha256::new();
                        let mut buf = [0u8; 8192];
                        while let Ok(n) = file.read(&mut buf) {
                            if n == 0 {
                                break;
                            }
                            hasher.update(&buf[..n]);
                        }
                        let digest: [u8; 32] = hasher.finalize().into();
                        map.insert(rel.to_string_lossy().replace('\\', "/"), digest);
                    }
                }
            }
        }
    }
    Ok(map)
}

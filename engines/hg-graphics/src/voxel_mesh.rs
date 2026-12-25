//! Original procedural voxel texture atlas and neighbor-culled 3D chunk mesher.
//!
//! Generates crisp `16×16` pixel tiles in pure Rust (zero copyrighted Minecraft assets) and
//! builds indexed triangle meshes with:
//! - Exposed-face culling across chunk boundaries.
//! - Opaque vs. transparent block classification (`Water`, `Glass`).
//! - Per-vertex stored lighting modulation (`BlockLight` / `SkyLight` combined factor).
//! - Explicit magenta/black diagnostic checkerboard tile for unknown block states.
//! - Bounded vertex capacity to protect memory on malformed or huge worlds.

use serde::{Deserialize, Serialize};

/// Edge size in pixels of one square block texture tile.
pub const TILE_SIZE: u32 = 16;
/// Number of horizontal tiles packed into the procedural block atlas.
pub const ATLAS_TILE_COUNT: u32 = 12;
/// Total atlas width in pixels (`192`).
pub const ATLAS_WIDTH: u32 = TILE_SIZE * ATLAS_TILE_COUNT;
/// Total atlas height in pixels (`16`).
pub const ATLAS_HEIGHT: u32 = TILE_SIZE;
/// Hard per-chunk vertex limit protecting GPU/CPU memory from malformed inputs.
pub const MAX_CHUNK_MESH_VERTICES: usize = 262_144;

/// Logical block texture tile indices in the horizontal atlas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u32)]
pub enum BlockTextureTile {
    /// Lush grass top surface.
    GrassTop = 0,
    /// Grass-edged dirt side face.
    GrassSide = 1,
    /// Packed soil/dirt block.
    Dirt = 2,
    /// Smooth/cobbled stone block.
    Stone = 3,
    /// Warm timber plank block.
    WoodPlanks = 4,
    /// Unlit interactable beacon block.
    BeaconIdle = 5,
    /// Activated interactable beacon block.
    BeaconLit = 6,
    /// Decorative brick/sandstone block.
    Sandstone = 7,
    /// Semi-transparent water surface tile.
    Water = 8,
    /// Tinted foliage leaves tile.
    Leaves = 9,
    /// Semi-transparent glass tile.
    Glass = 10,
    /// Diagnostic magenta/black checkerboard for unknown block states.
    Unknown = 11,
}

/// Render classification for a voxel ID during meshing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BlockClassification {
    /// Empty air block — emits no faces and never occludes neighbors.
    Air,
    /// Solid opaque block — culls adjacent opaque & transparent faces.
    Opaque,
    /// Translucent block (`water`, `glass`) — rendered in the alpha-blended pass.
    Transparent,
}

/// Classifies a visual `VoxelId` into [`BlockClassification`].
pub const fn classify_block(block_id: u16) -> BlockClassification {
    match block_id {
        0 => BlockClassification::Air,
        8 | 10 => BlockClassification::Transparent,
        _ => BlockClassification::Opaque,
    }
}

/// Returns `true` if `block_id` should be rendered in the transparent pass.
pub const fn is_transparent_block(block_id: u16) -> bool {
    matches!(classify_block(block_id), BlockClassification::Transparent)
}

/// Maps a numeric visual `VoxelId` and face normal Y (`+1`, `-1`, `0`) to a texture tile.
pub const fn tile_for_block(block_id: u16, normal_y: i32) -> BlockTextureTile {
    match block_id {
        1 => {
            if normal_y > 0 {
                BlockTextureTile::GrassTop
            } else if normal_y < 0 {
                BlockTextureTile::Dirt
            } else {
                BlockTextureTile::GrassSide
            }
        }
        2 => BlockTextureTile::Dirt,
        3 => BlockTextureTile::Stone,
        4 => BlockTextureTile::WoodPlanks,
        5 => BlockTextureTile::BeaconIdle,
        6 => BlockTextureTile::BeaconLit,
        7 => BlockTextureTile::Sandstone,
        8 => BlockTextureTile::Water,
        9 => BlockTextureTile::Leaves,
        10 => BlockTextureTile::Glass,
        _ => BlockTextureTile::Unknown,
    }
}

/// Generates a deterministic original `192×16` RGBA8 procedural block texture atlas.
pub fn generate_procedural_block_atlas() -> Vec<u8> {
    let mut pixels = vec![0u8; (ATLAS_WIDTH * ATLAS_HEIGHT * 4) as usize];
    for tile_idx in 0..ATLAS_TILE_COUNT {
        for y in 0..TILE_SIZE {
            for x in 0..TILE_SIZE {
                // Deterministic pseudo-random grain per texel (zero RNG dependency).
                let h = x
                    .wrapping_mul(374_761_393)
                    .wrapping_add(y.wrapping_mul(668_265_263))
                    .wrapping_add(tile_idx.wrapping_mul(2_246_822_519));
                let noise = (((h ^ (h >> 13)).wrapping_mul(1_274_126_177)) >> 24) as i32;
                let grain = (noise % 24) - 12;

                let (mut r, mut g, mut b, a) = match tile_idx {
                    0 => (86, 152, 62, 255), // GrassTop
                    1 => {
                        if y < 4 + ((x * 3) % 3) {
                            (86, 152, 62, 255) // Grass lip
                        } else {
                            (128, 92, 60, 255) // Dirt body
                        }
                    }
                    2 => (126, 90, 58, 255), // Dirt
                    3 => {
                        let mortar = if y % 8 == 0 || (x + (y / 8) * 4) % 8 == 0 {
                            -18
                        } else {
                            0
                        };
                        (134 + mortar, 136 + mortar, 140 + mortar, 255) // Stone
                    }
                    4 => {
                        let seam = if y % 4 == 0 { -22 } else { 0 };
                        (166 + seam, 126 + seam, 76 + seam, 255) // WoodPlanks
                    }
                    5 => {
                        let border = x == 0 || y == 0 || x == 15 || y == 15;
                        if border {
                            (58, 66, 78, 255)
                        } else {
                            (235, 160, 42, 255) // BeaconIdle
                        }
                    }
                    6 => {
                        let border = x == 0 || y == 0 || x == 15 || y == 15;
                        if border {
                            (44, 72, 68, 255)
                        } else {
                            (70, 236, 196, 255) // BeaconLit
                        }
                    }
                    7 => (208, 192, 148, 255), // Sandstone
                    8 => {
                        let ripple = if ((x + y) % 6) == 0 { 16 } else { 0 };
                        (44 + ripple, 118 + ripple, 212 + ripple, 175) // Water (translucent)
                    }
                    9 => {
                        let dark = if ((x ^ y) & 2) == 0 { -18 } else { 10 };
                        (56 + dark, 124 + dark, 44 + dark, 255) // Leaves
                    }
                    10 => {
                        let frame = x == 0 || y == 0 || x == 15 || y == 15;
                        let glint = x + y == 6 || x + y == 7;
                        if frame {
                            (196, 224, 240, 235)
                        } else if glint {
                            (228, 244, 255, 150)
                        } else {
                            (180, 218, 238, 100) // Glass (translucent)
                        }
                    }
                    _ => {
                        // Unknown block state diagnostic checkerboard (magenta/black, zero grain).
                        let checker = ((x / 4) + (y / 4)) & 1 == 0;
                        let px = tile_idx * TILE_SIZE + x;
                        let off = ((y * ATLAS_WIDTH + px) * 4) as usize;
                        pixels[off] = if checker { 235 } else { 18 };
                        pixels[off + 1] = 18;
                        pixels[off + 2] = if checker { 235 } else { 18 };
                        pixels[off + 3] = 255;
                        continue;
                    }
                };

                r = (r + grain).clamp(0, 255);
                g = (g + grain).clamp(0, 255);
                b = (b + grain).clamp(0, 255);

                let px = tile_idx * TILE_SIZE + x;
                let off = ((y * ATLAS_WIDTH + px) * 4) as usize;
                pixels[off] = r as u8;
                pixels[off + 1] = g as u8;
                pixels[off + 2] = b as u8;
                pixels[off + 3] = a;
            }
        }
    }
    pixels
}

/// GPU-ready voxel vertex with position, normal, atlas UV, and stored light factor (`0.0..=1.0`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wgpu-backend", derive(bytemuck::Pod, bytemuck::Zeroable))]
pub struct VoxelVertex {
    /// World-space vertex position.
    pub position: [f32; 3],
    /// Outward face normal.
    pub normal: [f32; 3],
    /// Atlas UV coordinates.
    pub uv: [f32; 2],
    /// Stored lighting multiplier derived from `BlockLight`/`SkyLight` (`1.0` when unavailable).
    pub light: f32,
}

/// Indexed 3D triangle mesh produced by [`build_chunk_mesh`] or [`build_chunk_mesh_with_light`].
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ChunkMesh {
    /// Interleaved vertices.
    pub vertices: Vec<VoxelVertex>,
    /// 32-bit triangle indices (CCW front-facing winding).
    pub indices: Vec<u32>,
    /// Number of exposed voxel faces emitted.
    pub face_count: usize,
}

/// Paired opaque and transparent meshes for a single chunk section.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ChunkMeshPair {
    /// Solid opaque geometry (depth write enabled).
    pub opaque: ChunkMesh,
    /// Translucent geometry (`water`, `glass`; rendered alpha-blended after opaque).
    pub transparent: ChunkMesh,
    /// True if mesh generation stopped early at [`MAX_CHUNK_MESH_VERTICES`].
    pub truncated: bool,
}

impl ChunkMeshPair {
    /// Returns true if neither opaque nor transparent geometry contains any faces.
    pub fn is_empty(&self) -> bool {
        self.opaque.face_count == 0 && self.transparent.face_count == 0
    }

    /// Total exposed faces emitted across opaque and transparent passes.
    pub fn total_faces(&self) -> usize {
        self.opaque.face_count + self.transparent.face_count
    }

    /// Total vertices emitted across opaque and transparent passes.
    pub fn total_vertices(&self) -> usize {
        self.opaque.vertices.len() + self.transparent.vertices.len()
    }
}

/// Six cardinal faces: `(normal, 4 CCW quad corner offsets)`.
const CARDINAL_FACES: [([i32; 3], [[f32; 3]; 4]); 6] = [
    // +Y (top)
    (
        [0, 1, 0],
        [
            [0.0, 1.0, 1.0],
            [1.0, 1.0, 1.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ],
    ),
    // -Y (bottom)
    (
        [0, -1, 0],
        [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
        ],
    ),
    // +X (east)
    (
        [1, 0, 0],
        [
            [1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, 1.0, 1.0],
        ],
    ),
    // -X (west)
    (
        [-1, 0, 0],
        [
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 1.0],
            [0.0, 1.0, 0.0],
        ],
    ),
    // +Z (south)
    (
        [0, 0, 1],
        [
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [1.0, 1.0, 1.0],
            [0.0, 1.0, 1.0],
        ],
    ),
    // -Z (north)
    (
        [0, 0, -1],
        [
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
        ],
    ),
];

/// Converts an optional stored light level (`0..=15`) into a linear shader factor.
///
/// When stored lighting is unavailable (`None`), returns a neutral `1.0` without
/// fabricating a light map value.
#[inline]
pub fn light_factor_from_level(level: Option<u8>) -> f32 {
    match level {
        Some(l) => 0.16 + (f32::from(l.min(15)) / 15.0) * 0.84,
        None => 1.0,
    }
}

/// Builds a neighbor-culled textured 3D mesh for a voxel grid of size `(sx, sy, sz)`.
///
/// Retained for backward compatibility with single-mesh Phase 14 callers; uses neutral lighting.
pub fn build_chunk_mesh<F>(sx: usize, sy: usize, sz: usize, voxel_at: F) -> ChunkMesh
where
    F: Fn(i32, i32, i32) -> u16,
{
    build_chunk_mesh_with_light(sx, sy, sz, [0.0, 0.0, 0.0], voxel_at, |_, _, _| None).opaque
}

/// Builds paired opaque and transparent meshes with world origin offset, cross-boundary
/// neighbor culling, and per-face stored lighting (`light_at` returns `Option<u8>` in `0..=15`).
pub fn build_chunk_mesh_with_light<F, L>(
    sx: usize,
    sy: usize,
    sz: usize,
    origin: [f32; 3],
    voxel_at: F,
    light_at: L,
) -> ChunkMeshPair
where
    F: Fn(i32, i32, i32) -> u16,
    L: Fn(i32, i32, i32) -> Option<u8>,
{
    let mut pair = ChunkMeshPair::default();
    let inv_tiles = 1.0_f32 / (ATLAS_TILE_COUNT as f32);

    'outer: for y in 0..sy as i32 {
        for z in 0..sz as i32 {
            for x in 0..sx as i32 {
                let block = voxel_at(x, y, z);
                let class = classify_block(block);
                if class == BlockClassification::Air {
                    continue;
                }
                for (normal, corners) in &CARDINAL_FACES {
                    let nx = x + normal[0];
                    let ny = y + normal[1];
                    let nz = z + normal[2];
                    let neighbor = voxel_at(nx, ny, nz);
                    let neighbor_class = classify_block(neighbor);

                    // Opaque faces are culled only by opaque neighbors; transparent faces are
                    // culled by opaque neighbors or identical transparent blocks (prevents
                    // interior water/glass seams).
                    let culled = match class {
                        BlockClassification::Opaque => {
                            neighbor_class == BlockClassification::Opaque
                        }
                        BlockClassification::Transparent => {
                            neighbor_class == BlockClassification::Opaque || neighbor == block
                        }
                        BlockClassification::Air => true,
                    };
                    if culled {
                        continue;
                    }

                    if pair.total_vertices() + 4 > MAX_CHUNK_MESH_VERTICES {
                        pair.truncated = true;
                        break 'outer;
                    }

                    let light = light_factor_from_level(light_at(nx, ny, nz));
                    let tile = tile_for_block(block, normal[1]) as u32;
                    let u0 = (tile as f32) * inv_tiles;
                    let u1 = ((tile + 1) as f32) * inv_tiles;
                    let uvs = [[u0, 1.0], [u1, 1.0], [u1, 0.0], [u0, 0.0]];
                    let n_f32 = [normal[0] as f32, normal[1] as f32, normal[2] as f32];

                    let target = match class {
                        BlockClassification::Opaque => &mut pair.opaque,
                        BlockClassification::Transparent => &mut pair.transparent,
                        BlockClassification::Air => continue,
                    };
                    let base = target.vertices.len() as u32;
                    for i in 0..4 {
                        target.vertices.push(VoxelVertex {
                            position: [
                                origin[0] + x as f32 + corners[i][0],
                                origin[1] + y as f32 + corners[i][1],
                                origin[2] + z as f32 + corners[i][2],
                            ],
                            normal: n_f32,
                            uv: uvs[i],
                            light,
                        });
                    }
                    target.indices.extend_from_slice(&[
                        base,
                        base + 1,
                        base + 2,
                        base,
                        base + 2,
                        base + 3,
                    ]);
                    target.face_count += 1;
                }
            }
        }
    }
    pair
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_atlas_has_expected_dimensions_and_unknown_tile() {
        let atlas = generate_procedural_block_atlas();
        assert_eq!(atlas.len(), (ATLAS_WIDTH * ATLAS_HEIGHT * 4) as usize);
        // Opaque tile (0 = GrassTop) has alpha 255.
        assert_eq!(atlas[3], 255);
        // Transparent tile (8 = Water) has alpha < 255.
        let water_off = ((8 * TILE_SIZE) * 4) as usize;
        assert!(atlas[water_off + 3] < 255);
        // Unknown block maps to Unknown diagnostic checkerboard tile (11).
        assert_eq!(tile_for_block(999, 1), BlockTextureTile::Unknown);
    }

    #[test]
    fn chunk_mesher_culls_hidden_neighbor_faces() {
        let mesh = build_chunk_mesh(2, 1, 1, |x, y, z| {
            if y == 0 && z == 0 && (x == 0 || x == 1) {
                1
            } else {
                0
            }
        });
        assert_eq!(mesh.face_count, 10);
        assert_eq!(mesh.vertices.len(), 40);
        assert_eq!(mesh.indices.len(), 60);
    }

    #[test]
    fn chunk_mesher_separates_transparent_applies_light_and_culls_boundaries() {
        // Stone at (0,0,0), Water at (1,0,0), Water at (2,0,0), plus stone across boundary at (-1,0,0).
        let pair = build_chunk_mesh_with_light(
            3,
            1,
            1,
            [16.0, 0.0, 0.0],
            |x, y, z| {
                if y == 0 && z == 0 {
                    match x {
                        -1 | 0 => 3, // stone
                        1 | 2 => 8,  // water
                        _ => 0,
                    }
                } else {
                    0
                }
            },
            |x, _, _| if x == 0 { Some(15) } else { Some(0) },
        );
        // Stone at (0,0,0): -X culled by stone at (-1,0,0); +X stays visible behind water! => 5 faces.
        assert_eq!(pair.opaque.face_count, 5);
        // Water pair: -X of (1,0,0) culled by stone; seam between (1,0,0)&(2,0,0) culled => 9 faces.
        assert_eq!(pair.transparent.face_count, 9);
        assert!(!pair.truncated);
        // World origin offset applied.
        assert!(pair.opaque.vertices.iter().all(|v| v.position[0] >= 16.0));
        // Stored light propagated from neighbor cell: +Y face samples (0,1,0) => 15 (1.0),
        // +X face samples (1,0,0) => 0 (0.16).
        let top_light = pair
            .opaque
            .vertices
            .iter()
            .find(|v| v.normal[1] > 0.5)
            .unwrap()
            .light;
        let east_light = pair
            .opaque
            .vertices
            .iter()
            .find(|v| v.normal[0] > 0.5)
            .unwrap()
            .light;
        assert!((top_light - 1.0).abs() < 1e-4);
        assert!((east_light - 0.16).abs() < 1e-4);
    }
}

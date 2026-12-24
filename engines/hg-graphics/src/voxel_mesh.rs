//! Original procedural voxel texture atlas and neighbor-culled 3D chunk mesher.
//!
//! Generates crisp `16×16` pixel tiles in pure Rust (zero copyrighted assets) and builds
//! indexed triangle meshes with back-face winding and exposed-face culling so only visible
//! block faces are submitted to the GPU.

use serde::{Deserialize, Serialize};

/// Edge size in pixels of one square block texture tile.
pub const TILE_SIZE: u32 = 16;
/// Number of horizontal tiles packed into the procedural block atlas.
pub const ATLAS_TILE_COUNT: u32 = 8;
/// Total atlas width in pixels (`128`).
pub const ATLAS_WIDTH: u32 = TILE_SIZE * ATLAS_TILE_COUNT;
/// Total atlas height in pixels (`16`).
pub const ATLAS_HEIGHT: u32 = TILE_SIZE;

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
}

/// Maps a numeric `hg-world` `VoxelId` and face normal Y (`+1`, `-1`, `0`) to a texture tile.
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
        _ => BlockTextureTile::Sandstone,
    }
}

/// Generates a deterministic original `128×16` RGBA8 procedural block texture atlas.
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

                let (mut r, mut g, mut b) = match tile_idx {
                    0 => (86, 152, 62), // GrassTop
                    1 => {
                        if y < 4 + ((x * 3) % 3) {
                            (86, 152, 62) // Grass lip
                        } else {
                            (128, 92, 60) // Dirt body
                        }
                    }
                    2 => (126, 90, 58), // Dirt
                    3 => {
                        let mortar = if y % 8 == 0 || (x + (y / 8) * 4) % 8 == 0 {
                            -18
                        } else {
                            0
                        };
                        (134 + mortar, 136 + mortar, 140 + mortar) // Stone
                    }
                    4 => {
                        let seam = if y % 4 == 0 { -22 } else { 0 };
                        (166 + seam, 126 + seam, 76 + seam) // WoodPlanks
                    }
                    5 => {
                        let border = x == 0 || y == 0 || x == 15 || y == 15;
                        if border {
                            (58, 66, 78)
                        } else {
                            (235, 160, 42) // BeaconIdle
                        }
                    }
                    6 => {
                        let border = x == 0 || y == 0 || x == 15 || y == 15;
                        if border {
                            (44, 72, 68)
                        } else {
                            (70, 236, 196) // BeaconLit
                        }
                    }
                    _ => (208, 192, 148), // Sandstone
                };

                r = (r + grain).clamp(0, 255);
                g = (g + grain).clamp(0, 255);
                b = (b + grain).clamp(0, 255);

                let px = tile_idx * TILE_SIZE + x;
                let off = ((y * ATLAS_WIDTH + px) * 4) as usize;
                pixels[off] = r as u8;
                pixels[off + 1] = g as u8;
                pixels[off + 2] = b as u8;
                pixels[off + 3] = 255;
            }
        }
    }
    pixels
}

/// GPU-ready voxel vertex with position, outward unit normal, and atlas UV coordinates.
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
}

/// Indexed 3D triangle mesh produced by [`build_chunk_mesh`].
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ChunkMesh {
    /// Interleaved vertices.
    pub vertices: Vec<VoxelVertex>,
    /// 32-bit triangle indices (CCW front-facing winding).
    pub indices: Vec<u32>,
    /// Number of exposed voxel faces emitted.
    pub face_count: usize,
}

/// Builds a neighbor-culled textured 3D mesh for a voxel grid of size `(sx, sy, sz)`.
///
/// `voxel_at(x, y, z)` returns `0` for air and non-zero for solid block IDs.
pub fn build_chunk_mesh<F>(sx: usize, sy: usize, sz: usize, voxel_at: F) -> ChunkMesh
where
    F: Fn(i32, i32, i32) -> u16,
{
    let mut mesh = ChunkMesh::default();
    let inv_tiles = 1.0_f32 / (ATLAS_TILE_COUNT as f32);

    // 6 cardinal faces: (normal, 4 CCW quad corner offsets, u/v signs)
    const FACES: [([i32; 3], [[f32; 3]; 4]); 6] = [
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

    for y in 0..sy as i32 {
        for z in 0..sz as i32 {
            for x in 0..sx as i32 {
                let block = voxel_at(x, y, z);
                if block == 0 {
                    continue;
                }
                for (normal, corners) in &FACES {
                    let nx = x + normal[0];
                    let ny = y + normal[1];
                    let nz = z + normal[2];
                    if voxel_at(nx, ny, nz) != 0 {
                        continue; // Cull hidden interior face
                    }
                    let tile = tile_for_block(block, normal[1]) as u32;
                    let u0 = (tile as f32) * inv_tiles;
                    let u1 = ((tile + 1) as f32) * inv_tiles;
                    let uvs = [[u0, 1.0], [u1, 1.0], [u1, 0.0], [u0, 0.0]];
                    let n_f32 = [normal[0] as f32, normal[1] as f32, normal[2] as f32];
                    let base = mesh.vertices.len() as u32;
                    for i in 0..4 {
                        mesh.vertices.push(VoxelVertex {
                            position: [
                                x as f32 + corners[i][0],
                                y as f32 + corners[i][1],
                                z as f32 + corners[i][2],
                            ],
                            normal: n_f32,
                            uv: uvs[i],
                        });
                    }
                    mesh.indices.extend_from_slice(&[
                        base,
                        base + 1,
                        base + 2,
                        base,
                        base + 2,
                        base + 3,
                    ]);
                    mesh.face_count += 1;
                }
            }
        }
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procedural_atlas_has_expected_dimensions_and_opaque_alpha() {
        let atlas = generate_procedural_block_atlas();
        assert_eq!(atlas.len(), (ATLAS_WIDTH * ATLAS_HEIGHT * 4) as usize);
        assert!(atlas.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
    }

    #[test]
    fn chunk_mesher_culls_hidden_neighbor_faces() {
        // Two adjacent solid blocks should emit 10 exposed faces (not 12).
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
}

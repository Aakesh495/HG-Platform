//! Phase 16 — Full Native Rust Minecraft Java Edition 26.3 Rendering & Player Systems Runner.
//!
//! Pipeline exercised (100% pure Rust, ZERO JVM):
//!   `McWorldLoader` → `McRenderChunk` → `McVisualBlockRegistry` → `hg_resource::ResourceRegistry`
//!   → Cross-chunk `build_chunk_mesh_with_light` → `hg_graphics::WgpuVoxelRenderer` (real GPU)
//!   → `McPlayerController` (gravity/ground/jump/WASD/AABB collision) → `hg_entity::EntityWorld`
//!   → `McChunkStreamer` → real FPS / frame-time / mesh / GPU upload diagnostics.
//!
//! Usage:
//!   - `--verify-gpu` : headless offscreen hardware GPU verification & readback check.
//!   - `--world <dir>`: optional path to a **disposable copy** of a real legal MC 26.3 world
//!     (falls back to `HG_MC_26_3_TEST_WORLD`, else generates an explicit
//!     `[SYNTHETIC]` 2×2 multi-chunk MC 26.3 world inside a temp directory).

use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use hg_entity::EntityWorld;
use hg_graphics::{build_chunk_mesh_with_light, ChunkMesh, WgpuVoxelRenderer, ATLAS_WIDTH};
use hg_resource::{ResourceKind, ResourceRegistry};
use hg_world::mc_world::{
    write_nbt, write_nbt_gzip, McChunkStreamer, McDimension, McPlayerController,
    McPlayerEntityState, McPlayerInput, McRenderChunk, McVisualBlockRegistry, McWorldLoader,
    NbtLimits, NbtTag, LIGHT_SECTION_BYTES, MINECRAFT_26_3_DATA_VERSION, REGION_SECTOR_BYTES,
};
use hg_world::{ChunkCoord, CHUNK_SIZE, CHUNK_VOLUME};
use tempfile::TempDir;

fn compound(entries: Vec<(&str, NbtTag)>) -> NbtTag {
    let mut map = BTreeMap::new();
    for (k, v) in entries {
        map.insert(k.to_string(), v);
    }
    NbtTag::Compound(map)
}

fn pack_non_spanning(indices: &[u16], bits: usize) -> Vec<i64> {
    let per_long = 64 / bits;
    let mut out = vec![0u64; indices.len().div_ceil(per_long)];
    let mask = (1u64 << bits) - 1;
    for (i, &val) in indices.iter().enumerate() {
        out[i / per_long] |= (u64::from(val) & mask) << ((i % per_long) * bits);
    }
    out.into_iter().map(|w| w as i64).collect()
}

/// Builds a synthetic, deterministic 2×2 multi-chunk MC 26.3 world (zero Mojang assets).
fn build_synthetic_26_3_world(root: &std::path::Path) {
    let level_dat = compound(vec![(
        "Data",
        compound(vec![
            (
                "LevelName",
                NbtTag::String("HG Synthetic 26.3 Multi-Chunk".into()),
            ),
            ("DataVersion", NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)),
            (
                "version_history",
                NbtTag::List(vec![NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)]),
            ),
            (
                "spawn",
                compound(vec![("pos", NbtTag::IntArray(vec![8, 5, 8]))]),
            ),
        ]),
    )]);
    fs::write(
        root.join("level.dat"),
        write_nbt_gzip("", &level_dat).unwrap(),
    )
    .unwrap();

    let reg_dir = root.join("dimensions/minecraft/overworld/region");
    fs::create_dir_all(&reg_dir).unwrap();

    let mut header = vec![0u8; REGION_SECTOR_BYTES * 2];
    let mut body = Vec::new();
    let mut next_sector: u32 = 2;

    let palette = vec![
        compound(vec![("id", NbtTag::String("minecraft:air".into()))]),
        compound(vec![("id", NbtTag::String("minecraft:grass_block".into()))]),
        compound(vec![("id", NbtTag::String("minecraft:stone".into()))]),
        compound(vec![(
            "id",
            NbtTag::String("minecraft:poplar_planks".into()),
        )]),
        compound(vec![("id", NbtTag::String("minecraft:water".into()))]),
        compound(vec![(
            "id",
            NbtTag::String("minecraft:poplar_leaves".into()),
        )]),
        compound(vec![("id", NbtTag::String("minecraft:glass".into()))]),
        compound(vec![(
            "id",
            NbtTag::String("minecraft:mystery_26_3_block".into()),
        )]),
    ];

    for cz in 0..2i32 {
        for cx in 0..2i32 {
            let mut idx = vec![0u16; CHUNK_VOLUME];
            let mut sky = vec![0i8; LIGHT_SECTION_BYTES];
            let mut blk = vec![0i8; LIGHT_SECTION_BYTES];

            for y in 0..CHUNK_SIZE {
                for z in 0..CHUNK_SIZE {
                    for x in 0..CHUNK_SIZE {
                        let lin = x + z * CHUNK_SIZE + y * CHUNK_SIZE * CHUNK_SIZE;
                        let wx = cx * 16 + x as i32;
                        let wz = cz * 16 + z as i32;
                        let b = if y == 0 {
                            2 // stone base
                        } else if y == 1 {
                            if (12..20).contains(&wx) && (12..20).contains(&wz) {
                                4 // translucent water basin across chunk seams!
                            } else {
                                1 // grass surface
                            }
                        } else if y == 2 && (wx == 10 && wz == 10) {
                            7 // unknown block -> magenta/black diagnostic checkerboard!
                        } else if (2..=4).contains(&y) && wx == 20 && (8..12).contains(&wz) {
                            3 // poplar planks wall for collision testing
                        } else if y == 3 && wx == 19 && wz == 10 {
                            6 // glass window
                        } else if y == 5 && (19..=21).contains(&wx) && (9..=11).contains(&wz) {
                            5 // poplar leaves canopy
                        } else {
                            0
                        };
                        idx[lin] = b;

                        // Stored lighting: darker inside western shadow region to prove shader shading!
                        let sky_val: u8 = if wx < 10 { 5 } else { 15 };
                        let blk_val: u8 = if (wx - 20).abs() < 3 && (wz - 10).abs() < 3 {
                            12
                        } else {
                            0
                        };
                        let byte_i = lin / 2;
                        if (lin & 1) == 0 {
                            sky[byte_i] = ((sky[byte_i] as u8 & 0xF0) | sky_val) as i8;
                            blk[byte_i] = ((blk[byte_i] as u8 & 0xF0) | blk_val) as i8;
                        } else {
                            sky[byte_i] = ((sky[byte_i] as u8 & 0x0F) | (sky_val << 4)) as i8;
                            blk[byte_i] = ((blk[byte_i] as u8 & 0x0F) | (blk_val << 4)) as i8;
                        }
                    }
                }
            }

            let chunk_nbt = compound(vec![
                ("DataVersion", NbtTag::Int(MINECRAFT_26_3_DATA_VERSION)),
                ("xPos", NbtTag::Int(cx)),
                ("yPos", NbtTag::Int(-4)),
                ("zPos", NbtTag::Int(cz)),
                ("Status", NbtTag::String("minecraft:full".into())),
                (
                    "sections",
                    NbtTag::List(vec![compound(vec![
                        ("Y", NbtTag::Byte(0)),
                        ("SkyLight", NbtTag::ByteArray(sky)),
                        ("BlockLight", NbtTag::ByteArray(blk)),
                        (
                            "block_states",
                            compound(vec![
                                ("palette", NbtTag::List(palette.clone())),
                                ("data", NbtTag::LongArray(pack_non_spanning(&idx, 4))),
                            ]),
                        ),
                        (
                            "biomes",
                            compound(vec![(
                                "palette",
                                NbtTag::List(vec![NbtTag::String(
                                    "minecraft:dappled_forest".into(),
                                )]),
                            )]),
                        ),
                    ])]),
                ),
            ]);

            let raw = write_nbt("", &chunk_nbt).unwrap();
            let mut zenc = ZlibEncoder::new(Vec::new(), Compression::default());
            zenc.write_all(&raw).unwrap();
            let zbytes = zenc.finish().unwrap();

            let slot = (cx as usize) + (cz as usize) * 32;
            let sector_count = (4 + 1 + zbytes.len()).div_ceil(REGION_SECTOR_BYTES) as u8;
            let off = next_sector.to_be_bytes();
            header[slot * 4..slot * 4 + 4].copy_from_slice(&[off[1], off[2], off[3], sector_count]);
            let mut buf = vec![0u8; usize::from(sector_count) * REGION_SECTOR_BYTES];
            buf[0..4].copy_from_slice(&((zbytes.len() + 1) as u32).to_be_bytes());
            buf[4] = 2; // Zlib
            buf[5..5 + zbytes.len()].copy_from_slice(&zbytes);
            body.extend_from_slice(&buf);
            next_sector += u32::from(sector_count);
        }
    }

    header.extend_from_slice(&body);
    fs::write(reg_dir.join("r.0.0.mca"), header).unwrap();
}

fn voxel_lookup(
    chunks: &BTreeMap<ChunkCoord, McRenderChunk>,
    wx: i32,
    wy: i32,
    wz: i32,
) -> Option<u16> {
    if !(0..CHUNK_SIZE as i32).contains(&wy) {
        let cx = wx.div_euclid(CHUNK_SIZE as i32);
        let cz = wz.div_euclid(CHUNK_SIZE as i32);
        return chunks.contains_key(&ChunkCoord::new(cx, cz)).then_some(0);
    }
    let cx = wx.div_euclid(CHUNK_SIZE as i32);
    let cz = wz.div_euclid(CHUNK_SIZE as i32);
    let lx = wx.rem_euclid(CHUNK_SIZE as i32) as usize;
    let lz = wz.rem_euclid(CHUNK_SIZE as i32) as usize;
    let chunk = chunks.get(&ChunkCoord::new(cx, cz))?;
    chunk.voxels.get(lx, wy as usize, lz).ok()
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let verify_gpu = args.iter().any(|a| a == "--verify-gpu");
    let custom_world = args
        .windows(2)
        .find(|w| w[0] == "--world")
        .map(|w| PathBuf::from(&w[1]))
        .or_else(|| env::var_os("HG_MC_26_3_TEST_WORLD").map(PathBuf::from));

    let mut _tmp_guard: Option<TempDir> = None;
    let (world_dir, source_label) = if let Some(path) = custom_world {
        let label = format!("REAL_FIXTURE ({})", path.display());
        (path, label)
    } else {
        let tmp = TempDir::new().unwrap();
        build_synthetic_26_3_world(tmp.path());
        let p = tmp.path().to_path_buf();
        _tmp_guard = Some(tmp);
        (p, "SYNTHETIC_26_3_2x2".to_string())
    };

    // 1. Register placeholder atlas inside HG Resource Registry.
    let mut resources = ResourceRegistry::new(None, 4 * 1024 * 1024).unwrap();
    let atlas_id = resources
        .register_protected_asset(
            "textures/mc_26_3_procedural_atlas.rgba",
            ResourceKind::Texture,
        )
        .unwrap();
    println!(
        "Resource atlas registered: {:?} (width={ATLAS_WIDTH})",
        atlas_id
    );

    // 2. Load MC 26.3 world read-only via McWorldLoader.
    let t_load = Instant::now();
    let mut loader = McWorldLoader::open_readonly(&world_dir, NbtLimits::default()).unwrap();
    let mut visual_reg = McVisualBlockRegistry::new();
    let mut streamer = McChunkStreamer::new(2);
    let (tickets, _) = streamer.update_center(ChunkCoord::new(0, 0));

    let mut render_chunks = BTreeMap::new();
    for ticket in tickets {
        if !streamer.is_ticket_current(ticket) {
            continue;
        }
        if let Ok(Some(mc_chunk)) =
            loader.load_chunk(McDimension::Overworld, ticket.coord.x, ticket.coord.z)
        {
            if let Ok(rc) = McRenderChunk::from_mc_chunk(
                McDimension::Overworld,
                &mc_chunk,
                0,
                &mut visual_reg,
                ticket.generation,
            ) {
                render_chunks.insert(rc.coord, rc);
            }
        }
    }
    let load_us = t_load.elapsed().as_micros();
    println!(
        "World Source: {source_label} | DataVersion={:?} | Loaded Chunks={} | Load={}us",
        loader.metadata().data_version,
        render_chunks.len(),
        load_us
    );
    println!(
        "Unknown block IDs preserved (diagnostic tile): {:?}",
        visual_reg.unknown_blocks()
    );

    // 3. Generate cross-chunk boundary-culled meshes with stored lighting.
    let t_mesh = Instant::now();
    let mut built_meshes = Vec::new();
    for (&coord, rc) in &render_chunks {
        let origin = [(coord.x * 16) as f32, 0.0, (coord.z * 16) as f32];
        let pair = build_chunk_mesh_with_light(
            CHUNK_SIZE,
            CHUNK_SIZE,
            CHUNK_SIZE,
            origin,
            |lx, ly, lz| {
                let wx = coord.x * 16 + lx;
                let wz = coord.z * 16 + lz;
                voxel_lookup(&render_chunks, wx, ly, wz).unwrap_or(0)
            },
            |lx, ly, lz| {
                if (0..CHUNK_SIZE as i32).contains(&lx)
                    && (0..CHUNK_SIZE as i32).contains(&ly)
                    && (0..CHUNK_SIZE as i32).contains(&lz)
                {
                    rc.combined_light_at(lx as usize, ly as usize, lz as usize)
                } else {
                    None
                }
            },
        );
        built_meshes.push((coord, pair));
    }
    let mesh_us = t_mesh.elapsed().as_micros();

    // 4. Initialize real GPU renderer (AMD Radeon Vulkan) and upload all chunks.
    let (mut renderer, _instance) =
        WgpuVoxelRenderer::new_offscreen(&ChunkMesh::default()).unwrap();
    let info = renderer.adapter_info();
    println!(
        "GPU Adapter: {} | Backend: {:?} | Type: {:?} | Driver: {}",
        info.name, info.backend, info.device_type, info.driver
    );

    let t_upload = Instant::now();
    for (coord, pair) in &built_meshes {
        renderer.upload_chunk_mesh((coord.x, coord.z), pair);
    }
    let upload_us = t_upload.elapsed().as_micros();
    let stats = renderer.render_stats();
    println!(
        "GPU Chunks={} | OpaqueFaces={} | TransparentFaces={} | Vertices={} | Mesh={}us | Upload={}us",
        stats.visible_chunks, stats.opaque_faces, stats.transparent_faces, stats.vertex_count, mesh_us, upload_us
    );

    // 5. Run player controller, AABB voxel collision, and HG Entity sync.
    let mut player =
        McPlayerController::new("NativePlayer", McDimension::Overworld, [15.5, 4.0, 15.5]);
    player.yaw_rad = std::f32::consts::FRAC_PI_4;
    let idle = McPlayerInput::default();
    for _ in 0..45 {
        player.step(&idle, 1.0 / 60.0, |x, y, z| {
            voxel_lookup(&render_chunks, x, y, z)
        });
    }
    let mut entity_world = EntityWorld::new();
    entity_world
        .register_component::<McPlayerEntityState>()
        .unwrap();
    let peid = entity_world.spawn().unwrap();
    entity_world.insert(peid, player.snapshot()).unwrap();

    // 6. Render real GPU frames & measure frame times.
    let mut frame_us = Vec::with_capacity(12);
    renderer.update_camera([6.0, 9.0, 26.0], [16.0, 2.0, 10.0], 16.0 / 9.0);
    let frame_a = renderer.render_offscreen_rgba(320, 180).unwrap();

    let walk = McPlayerInput {
        forward: 1.0,
        ..Default::default()
    };
    for _ in 0..12 {
        player.step(&walk, 1.0 / 60.0, |x, y, z| {
            voxel_lookup(&render_chunks, x, y, z)
        });
        let t0 = Instant::now();
        renderer.update_camera(player.eye_position(), player.look_target(), 16.0 / 9.0);
        let _ = renderer.render_offscreen_rgba(320, 180).unwrap();
        frame_us.push(t0.elapsed().as_micros());
    }
    let frame_b = renderer.render_offscreen_rgba(320, 180).unwrap();
    frame_us.sort_unstable();
    let avg_us: u128 = frame_us.iter().sum::<u128>() / frame_us.len() as u128;
    let p95_us = frame_us[(frame_us.len() * 95) / 100];
    let p99_us = frame_us[frame_us.len() - 1];

    let unique_colors: HashSet<[u8; 4]> = frame_a.as_chunks::<4>().0.iter().copied().collect();
    let diff_pixels = frame_a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(frame_b.as_chunks::<4>().0.iter())
        .filter(|(a, b)| a != b)
        .count();

    println!(
        "Offscreen GPU Frame: unique_colors={} | camera_move_changed_pixels={} | avg={}us p95={}us p99={}us",
        unique_colors.len(),
        diff_pixels,
        avg_us,
        p95_us,
        p99_us
    );
    println!(
        "Player State: pos={:?} grounded={} queue_depth={}",
        player.position,
        player.grounded,
        streamer.queue_depth()
    );

    assert!(
        unique_colors.len() >= 10,
        "expected rich textured multi-chunk render"
    );
    assert!(
        diff_pixels > 1000,
        "expected camera motion to change rendered frame"
    );
    if verify_gpu {
        println!("PHASE_16_REAL_GPU_MC_26_3_VERIFICATION=OK");
    }
}

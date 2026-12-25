//! Phase 16.1 — Native Rust Minecraft Java Edition 26.3 Real-World Validator & Live Window.
//!
//! Pipeline exercised (100% pure Rust, ZERO JVM):
//!   `McWorldLoader` → `McRenderChunk` → `McVisualBlockRegistry` → `hg_resource::ResourceRegistry`
//!   → optional user-supplied resource pack (`--resource-pack <dir|zip>`)
//!   → Cross-chunk `build_chunk_mesh_with_light` → `hg_graphics::WgpuVoxelRenderer` (real GPU)
//!   → `McPlayerController` (gravity/ground/jump/WASD/mouse-look/AABB collision)
//!   → `hg_entity::EntityWorld` → `McChunkStreamer`.
//!
//! Modes:
//!   - `--live-window`             : opens interactive Windows 11 `winit` window (WASD/Arrows/Space/Shift/Esc).
//!   - `--verify-window-smoke <N>` : opens real `winit` swapchain window, presents `<N>` live frames
//!     with camera movement & player simulation, prints real live-window FPS/frame-times, exits 0.
//!   - `--verify-gpu`              : offscreen GPU readback check (labeled separately from live FPS).
//!   - `--validate-world`          : read-only SHA-256 pre/post validation report (redacts local path).
//!   - `--world <dir>`             : optional disposable copy of a real legal MC 26.3 world
//!     (falls back to `HG_MC_26_3_TEST_WORLD`, else explicit `[SYNTHETIC]` 2×2 fixture).
//!   - `--resource-pack <dir|zip>` : optional user-supplied MC resource pack (falls back safely to
//!     the original procedural atlas for any missing or rejected textures).

use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use flate2::write::ZlibEncoder;
use flate2::Compression;
use hg_entity::EntityWorld;
use hg_graphics::{
    build_chunk_mesh_with_light, generate_procedural_block_atlas, wgpu, winit, ChunkMesh,
    WgpuVoxelRenderer, ATLAS_WIDTH,
};
use hg_resource::{ResourceKind, ResourceRegistry};
use hg_world::mc_world::{
    load_user_resource_pack, validate_world_readonly, write_nbt, write_nbt_gzip, McChunkStreamer,
    McDimension, McPlayerController, McPlayerEntityState, McPlayerInput, McRenderChunk,
    McVisualBlockRegistry, McWorldLoader, NbtLimits, NbtTag, LIGHT_SECTION_BYTES,
    MINECRAFT_26_3_DATA_VERSION, REGION_SECTOR_BYTES,
};
use hg_world::{ChunkCoord, CHUNK_SIZE, CHUNK_VOLUME};
use tempfile::TempDir;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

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
                        idx[lin] = if y == 0 {
                            2
                        } else if y == 1 {
                            if (12..20).contains(&wx) && (12..20).contains(&wz) {
                                4
                            } else {
                                1
                            }
                        } else if y == 2 && wx == 10 && wz == 10 {
                            7
                        } else if (2..=4).contains(&y) && wx == 20 && (8..12).contains(&wz) {
                            3
                        } else if y == 3 && wx == 19 && wz == 10 {
                            6
                        } else if y == 5 && (19..=21).contains(&wx) && (9..=11).contains(&wz) {
                            5
                        } else {
                            0
                        };
                        let sky_val: u8 = if wx < 10 { 5 } else { 15 };
                        let blk_val: u8 = if (wx - 20).abs() < 3 && (wz - 10).abs() < 3 {
                            12
                        } else {
                            0
                        };
                        let bi = lin / 2;
                        if (lin & 1) == 0 {
                            sky[bi] = ((sky[bi] as u8 & 0xF0) | sky_val) as i8;
                            blk[bi] = ((blk[bi] as u8 & 0xF0) | blk_val) as i8;
                        } else {
                            sky[bi] = ((sky[bi] as u8 & 0x0F) | (sky_val << 4)) as i8;
                            blk[bi] = ((blk[bi] as u8 & 0x0F) | (blk_val << 4)) as i8;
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
            buf[4] = 2;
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
    let cx = wx.div_euclid(CHUNK_SIZE as i32);
    let cz = wz.div_euclid(CHUNK_SIZE as i32);
    if !(0..CHUNK_SIZE as i32).contains(&wy) {
        return chunks.contains_key(&ChunkCoord::new(cx, cz)).then_some(0);
    }
    let lx = wx.rem_euclid(CHUNK_SIZE as i32) as usize;
    let lz = wz.rem_euclid(CHUNK_SIZE as i32) as usize;
    chunks
        .get(&ChunkCoord::new(cx, cz))?
        .voxels
        .get(lx, wy as usize, lz)
        .ok()
}

struct LiveWindowApp {
    window: Option<Arc<Window>>,
    renderer: Option<WgpuVoxelRenderer>,
    surface: Option<wgpu::Surface<'static>>,
    surface_config: Option<wgpu::SurfaceConfiguration>,
    render_chunks: BTreeMap<ChunkCoord, McRenderChunk>,
    built_meshes: Vec<(ChunkCoord, hg_graphics::ChunkMeshPair)>,
    atlas_rgba: Option<Vec<u8>>,
    player: McPlayerController,
    keys: HashSet<KeyCode>,
    last_frame: Instant,
    frame_times_us: Vec<u128>,
    smoke_limit: Option<usize>,
    frames_presented: usize,
    resizes_handled: usize,
}

impl ApplicationHandler for LiveWindowApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("HG Platform 2.0 — Minecraft 26.3 Native (Pure Rust)")
            .with_inner_size(LogicalSize::new(960.0, 540.0));
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .expect("create native window"),
        );
        let (mut renderer, surface, config) =
            WgpuVoxelRenderer::new_for_window(Arc::clone(&window), &ChunkMesh::default())
                .expect("init wgpu window renderer");
        let info = renderer.adapter_info();
        println!(
            "Live Window GPU Adapter: {} | Backend: {:?} | Type: {:?}",
            info.name, info.backend, info.device_type
        );
        if let Some(rgba) = self.atlas_rgba.as_deref() {
            renderer.update_atlas_rgba(rgba).expect("upload atlas");
        }
        for (coord, pair) in &self.built_meshes {
            renderer.upload_chunk_mesh((coord.x, coord.z), pair);
        }
        let stats = renderer.render_stats();
        println!(
            "Live Window Chunks={} | OpaqueFaces={} | TransparentFaces={} | Vertices={}",
            stats.visible_chunks, stats.opaque_faces, stats.transparent_faces, stats.vertex_count
        );
        window.request_redraw();
        self.window = Some(window);
        self.renderer = Some(renderer);
        self.surface = Some(surface);
        self.surface_config = Some(config);
        self.last_frame = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Focused(false) => self.keys.clear(),
            WindowEvent::Resized(size) => {
                if let (Some(renderer), Some(surface), Some(cfg)) = (
                    self.renderer.as_ref(),
                    self.surface.as_ref(),
                    self.surface_config.as_mut(),
                ) {
                    renderer.resize_surface(surface, cfg, size.width, size.height);
                    self.resizes_handled += 1;
                }
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        physical_key: PhysicalKey::Code(code),
                        state,
                        ..
                    },
                ..
            } => {
                if state == ElementState::Pressed {
                    if code == KeyCode::Escape {
                        event_loop.exit();
                        return;
                    }
                    self.keys.insert(code);
                } else {
                    self.keys.remove(&code);
                }
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let dt = now.duration_since(self.last_frame).as_secs_f32();
                self.last_frame = now;

                let mut input = McPlayerInput::default();
                if self.smoke_limit.is_some() {
                    input.forward = 1.0;
                    input.mouse_dx = 3.0;
                } else {
                    if self.keys.contains(&KeyCode::KeyW) {
                        input.forward += 1.0;
                    }
                    if self.keys.contains(&KeyCode::KeyS) {
                        input.forward -= 1.0;
                    }
                    if self.keys.contains(&KeyCode::KeyD) {
                        input.strafe += 1.0;
                    }
                    if self.keys.contains(&KeyCode::KeyA) {
                        input.strafe -= 1.0;
                    }
                    if self.keys.contains(&KeyCode::Space) {
                        input.jump = true;
                    }
                    if self.keys.contains(&KeyCode::ShiftLeft) {
                        input.sprint = true;
                    }
                    if self.keys.contains(&KeyCode::ArrowLeft) {
                        input.mouse_dx -= 8.0;
                    }
                    if self.keys.contains(&KeyCode::ArrowRight) {
                        input.mouse_dx += 8.0;
                    }
                    if self.keys.contains(&KeyCode::ArrowUp) {
                        input.mouse_dy -= 6.0;
                    }
                    if self.keys.contains(&KeyCode::ArrowDown) {
                        input.mouse_dy += 6.0;
                    }
                }

                let rc_ref = &self.render_chunks;
                self.player.step(&input, dt.max(1.0 / 120.0), |x, y, z| {
                    voxel_lookup(rc_ref, x, y, z)
                });

                let t_frame = Instant::now();
                if let (Some(renderer), Some(surface), Some(cfg), Some(win)) = (
                    self.renderer.as_ref(),
                    self.surface.as_ref(),
                    self.surface_config.as_mut(),
                    self.window.as_ref(),
                ) {
                    let aspect = (cfg.width as f32) / (cfg.height.max(1) as f32);
                    renderer.update_camera(
                        self.player.eye_position(),
                        self.player.look_target(),
                        aspect,
                    );
                    match renderer.render_to_surface(surface, cfg) {
                        Ok(()) => {
                            self.frame_times_us.push(t_frame.elapsed().as_micros());
                            self.frames_presented += 1;
                        }
                        Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                            let s = win.inner_size();
                            renderer.resize_surface(surface, cfg, s.width, s.height);
                        }
                        Err(wgpu::SurfaceError::OutOfMemory) => event_loop.exit(),
                        Err(wgpu::SurfaceError::Timeout) => {}
                    }
                    if self.smoke_limit == Some(self.frames_presented) {
                        event_loop.exit();
                        return;
                    }
                    win.request_redraw();
                }
            }
            _ => {}
        }
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let verify_gpu = args.iter().any(|a| a == "--verify-gpu");
    let validate_only = args.iter().any(|a| a == "--validate-world");
    let live_window = args.iter().any(|a| a == "--live-window");
    let smoke_frames = args
        .windows(2)
        .find(|w| w[0] == "--verify-window-smoke")
        .and_then(|w| w[1].parse::<usize>().ok());
    let pack_path = args
        .windows(2)
        .find(|w| w[0] == "--resource-pack")
        .map(|w| PathBuf::from(&w[1]));
    let custom_world = args
        .windows(2)
        .find(|w| w[0] == "--world")
        .map(|w| PathBuf::from(&w[1]))
        .or_else(|| env::var_os("HG_MC_26_3_TEST_WORLD").map(PathBuf::from));

    let mut _tmp_guard: Option<TempDir> = None;
    let (world_dir, source_label) = if let Some(path) = custom_world {
        (
            path,
            "USER_SUPPLIED_WORLD_FIXTURE (path redacted)".to_string(),
        )
    } else {
        let tmp = TempDir::new().unwrap();
        build_synthetic_26_3_world(tmp.path());
        let p = tmp.path().to_path_buf();
        _tmp_guard = Some(tmp);
        (p, "SYNTHETIC_26_3_2x2".to_string())
    };

    if validate_only {
        let report = validate_world_readonly(&world_dir, 64).expect("validate world");
        println!("World Source: {source_label}");
        println!("{}", serde_json::to_string_pretty(&report).unwrap());
        assert!(
            report.read_only_integrity_verified,
            "source world bytes changed during read-only validation!"
        );
        return;
    }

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

    let fallback = generate_procedural_block_atlas();
    let patched_atlas = if let Some(ref p) = pack_path {
        let loaded = load_user_resource_pack(p, &fallback).expect("load user resource pack");
        println!(
            "Resource Pack: kind={} format={:?} mc26_3={} loaded={} missing={} rejected={}",
            loaded.report.source_kind,
            loaded.report.pack_format,
            loaded.report.matches_mc_26_3_format,
            loaded.report.loaded_textures.len(),
            loaded.report.missing_textures.len(),
            loaded.report.rejected_entries.len(),
        );
        Some(loaded.atlas_rgba)
    } else {
        None
    };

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
                voxel_lookup(&render_chunks, coord.x * 16 + lx, ly, coord.z * 16 + lz).unwrap_or(0)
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

    let mut player =
        McPlayerController::new("NativePlayer", McDimension::Overworld, [15.5, 4.0, 15.5]);
    player.yaw_rad = std::f32::consts::FRAC_PI_4;

    if live_window || smoke_frames.is_some() {
        let event_loop = EventLoop::new().expect("create event loop");
        let mut app = LiveWindowApp {
            window: None,
            renderer: None,
            surface: None,
            surface_config: None,
            render_chunks,
            built_meshes,
            atlas_rgba: patched_atlas,
            player,
            keys: HashSet::new(),
            last_frame: Instant::now(),
            frame_times_us: Vec::new(),
            smoke_limit: smoke_frames,
            frames_presented: 0,
            resizes_handled: 0,
        };
        event_loop.run_app(&mut app).expect("run live window");
        if !app.frame_times_us.is_empty() {
            app.frame_times_us.sort_unstable();
            let n = app.frame_times_us.len();
            let avg_us = app.frame_times_us.iter().sum::<u128>() / (n as u128);
            let p95_us = app.frame_times_us[((n - 1) * 95) / 100];
            let p99_us = app.frame_times_us[((n - 1) * 99) / 100];
            let fps_eq = 1_000_000.0 / (avg_us.max(1) as f64);
            println!(
                "LIVE_WINDOW_SWAPCHAIN: frames={} resizes={} avg={}us p95={}us p99={}us fps_eq={:.1} player_pos={:?} grounded={}",
                app.frames_presented,
                app.resizes_handled,
                avg_us,
                p95_us,
                p99_us,
                fps_eq,
                app.player.position,
                app.player.grounded
            );
            if smoke_frames.is_some() {
                assert!(app.frames_presented >= smoke_frames.unwrap_or(1));
                println!("PHASE_16_1_LIVE_WINDOW_SMOKE=OK");
            }
        }
        return;
    }

    // Offscreen verification path (labeled clearly separately from live-window FPS).
    let (mut renderer, _instance) =
        WgpuVoxelRenderer::new_offscreen(&ChunkMesh::default()).unwrap();
    let info = renderer.adapter_info();
    println!(
        "GPU Adapter: {} | Backend: {:?} | Type: {:?} | Driver: {}",
        info.name, info.backend, info.device_type, info.driver
    );
    if let Some(rgba) = patched_atlas.as_deref() {
        renderer.update_atlas_rgba(rgba).unwrap();
    }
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

    renderer.update_camera([6.0, 9.0, 26.0], [16.0, 2.0, 10.0], 16.0 / 9.0);
    let frame_a = renderer.render_offscreen_rgba(320, 180).unwrap();
    let walk = McPlayerInput {
        forward: 1.0,
        ..Default::default()
    };
    let mut frame_us = Vec::with_capacity(12);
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
    let avg_us = frame_us.iter().sum::<u128>() / (frame_us.len() as u128);
    let unique_colors: HashSet<[u8; 4]> = frame_a.as_chunks::<4>().0.iter().copied().collect();
    let diff_pixels = frame_a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(frame_b.as_chunks::<4>().0.iter())
        .filter(|(a, b)| a != b)
        .count();
    println!(
        "OFFSCREEN_READBACK (NOT live FPS): unique_colors={} | camera_move_changed_pixels={} | avg={}us p95={}us",
        unique_colors.len(),
        diff_pixels,
        avg_us,
        frame_us[(frame_us.len() * 95) / 100]
    );
    assert!(unique_colors.len() >= 10);
    assert!(diff_pixels > 1000);
    if verify_gpu {
        println!("PHASE_16_REAL_GPU_MC_26_3_VERIFICATION=OK");
    }
}

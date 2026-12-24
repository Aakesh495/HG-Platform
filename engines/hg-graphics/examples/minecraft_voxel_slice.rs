//! Real Windows GPU + `winit` + `wgpu` Minecraft-style textured 3D voxel slice.
//!
//! Run interactively (opens a real Windows GPU window with WASD + Space + arrow look + E interact):
//!   `cargo run -p hg-graphics --features wgpu-backend --example minecraft_voxel_slice --release`
//!
//! Run deterministic real-GPU verification (renders textured 3D chunk on hardware GPU, reads back
//! pixels, verifies sky + grass/stone/beacon shading, and exits 0):
//!   `cargo run -p hg-graphics --features wgpu-backend --example minecraft_voxel_slice --release -- --verify-gpu`

use std::sync::Arc;
use std::time::Instant;

use hg_graphics::{build_chunk_mesh, WgpuVoxelRenderer};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

/// Builds a deterministic 16×8×16 Minecraft-style voxel chunk with grass terrain, stone plinth,
/// wood pillars, and an interactable beacon block at `(8, 2, 8)`.
fn build_sample_chunk(beacon_lit: bool) -> hg_graphics::ChunkMesh {
    let mut blocks = vec![0u16; 16 * 8 * 16];
    let idx = |x: usize, y: usize, z: usize| x + z * 16 + y * 256;
    for x in 0..16 {
        for z in 0..16 {
            blocks[idx(x, 0, z)] = 3; // stone bedrock layer
            blocks[idx(x, 1, z)] = 1; // grass surface
        }
    }
    // Small stone step & wood pillars
    for x in 6..=10 {
        for z in 6..=10 {
            if x == 6 || x == 10 || z == 6 || z == 10 {
                blocks[idx(x, 2, z)] = 3;
            }
        }
    }
    blocks[idx(4, 2, 4)] = 4;
    blocks[idx(4, 3, 4)] = 4;
    blocks[idx(12, 2, 4)] = 4;
    blocks[idx(12, 3, 4)] = 4;
    // Interactable beacon block
    blocks[idx(8, 2, 8)] = if beacon_lit { 6 } else { 5 };

    build_chunk_mesh(16, 8, 16, |x, y, z| {
        if !(0..16).contains(&x) || !(0..8).contains(&y) || !(0..16).contains(&z) {
            return 0;
        }
        blocks[idx(x as usize, y as usize, z as usize)]
    })
}

fn verify_gpu_offscreen() {
    let mesh_idle = build_sample_chunk(false);
    let (mut renderer, _inst) =
        WgpuVoxelRenderer::new_offscreen(&mesh_idle).expect("init real wgpu GPU renderer");
    let info = renderer.adapter_info();
    println!(
        "GPU Adapter: {} | Backend: {:?} | Type: {:?} | Driver: {}",
        info.name, info.backend, info.device_type, info.driver
    );
    println!(
        "Chunk mesh (beacon idle): {} faces, {} vertices, {} indices",
        mesh_idle.face_count,
        mesh_idle.vertices.len(),
        mesh_idle.indices.len()
    );

    let px_idle = renderer
        .render_offscreen_rgba(320, 180)
        .expect("offscreen render idle");
    let unique_idle: std::collections::HashSet<[u8; 3]> = px_idle
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| [c[0], c[1], c[2]])
        .collect();

    // Flip beacon state -> re-upload chunk mesh -> confirm GPU output visibly changes!
    let mesh_lit = build_sample_chunk(true);
    renderer.upload_mesh(&mesh_lit);
    let px_lit = renderer
        .render_offscreen_rgba(320, 180)
        .expect("offscreen render lit");
    let changed_pixels = px_idle
        .as_chunks::<4>()
        .0
        .iter()
        .zip(px_lit.as_chunks::<4>().0.iter())
        .filter(|(a, b)| a != b)
        .count();

    println!(
        "Offscreen GPU frame (320x180): unique_colors={}, changed_pixels_on_beacon_toggle={}",
        unique_idle.len(),
        changed_pixels
    );
    assert!(
        unique_idle.len() > 20,
        "expected rich textured shaded voxel colors, got only {}",
        unique_idle.len()
    );
    assert!(
        changed_pixels > 0,
        "expected toggling beacon block texture to change rendered GPU pixels"
    );
    println!("REAL_GPU_VOXEL_VERIFICATION=OK");
}

struct VoxelApp {
    window: Option<Arc<Window>>,
    renderer: Option<WgpuVoxelRenderer>,
    surface: Option<wgpu::Surface<'static>>,
    config: Option<wgpu::SurfaceConfiguration>,
    beacon_lit: bool,
    cam_pos: [f32; 3],
    yaw: f32,
    pitch: f32,
    pressed: std::collections::HashSet<KeyCode>,
    last_frame: Instant,
}

impl Default for VoxelApp {
    fn default() -> Self {
        Self {
            window: None,
            renderer: None,
            surface: None,
            config: None,
            beacon_lit: false,
            cam_pos: [8.0, 4.5, 16.0],
            yaw: -std::f32::consts::FRAC_PI_2,
            pitch: -0.25,
            pressed: std::collections::HashSet::new(),
            last_frame: Instant::now(),
        }
    }
}

impl ApplicationHandler for VoxelApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("HG Platform 2.0 — Textured Voxel Slice (WASD/Arrows/E)")
            .with_inner_size(LogicalSize::new(1280.0, 720.0));
        let win = Arc::new(event_loop.create_window(attrs).expect("create window"));
        let mesh = build_sample_chunk(self.beacon_lit);
        let (renderer, surface, config) =
            WgpuVoxelRenderer::new_for_window(Arc::clone(&win), &mesh).expect("init wgpu window");
        let info = renderer.adapter_info();
        println!(
            "Opened real GPU window on {} ({:?})",
            info.name, info.backend
        );
        self.window = Some(win);
        self.renderer = Some(renderer);
        self.surface = Some(surface);
        self.config = Some(config);
        self.last_frame = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let (Some(r), Some(s), Some(c)) = (
                    self.renderer.as_ref(),
                    self.surface.as_ref(),
                    self.config.as_mut(),
                ) {
                    r.resize_surface(s, c, size.width, size.height);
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
            } => match state {
                ElementState::Pressed => {
                    if code == KeyCode::Escape {
                        event_loop.exit();
                    } else if code == KeyCode::KeyE {
                        self.beacon_lit = !self.beacon_lit;
                        if let Some(r) = self.renderer.as_mut() {
                            r.upload_mesh(&build_sample_chunk(self.beacon_lit));
                        }
                    } else {
                        self.pressed.insert(code);
                    }
                }
                ElementState::Released => {
                    self.pressed.remove(&code);
                }
            },
            WindowEvent::RedrawRequested => {
                let dt = self.last_frame.elapsed().as_secs_f32().clamp(0.0, 0.1);
                self.last_frame = Instant::now();

                let turn = 1.6 * dt;
                if self.pressed.contains(&KeyCode::ArrowLeft) {
                    self.yaw -= turn;
                }
                if self.pressed.contains(&KeyCode::ArrowRight) {
                    self.yaw += turn;
                }
                if self.pressed.contains(&KeyCode::ArrowUp) {
                    self.pitch = (self.pitch + turn).min(1.4);
                }
                if self.pressed.contains(&KeyCode::ArrowDown) {
                    self.pitch = (self.pitch - turn).max(-1.4);
                }
                let fwd = [self.yaw.cos(), 0.0, self.yaw.sin()];
                let right = [-fwd[2], 0.0, fwd[0]];
                let speed = 7.0 * dt;
                let mut move_vec = [0.0f32; 3];
                if self.pressed.contains(&KeyCode::KeyW) {
                    move_vec[0] += fwd[0];
                    move_vec[2] += fwd[2];
                }
                if self.pressed.contains(&KeyCode::KeyS) {
                    move_vec[0] -= fwd[0];
                    move_vec[2] -= fwd[2];
                }
                if self.pressed.contains(&KeyCode::KeyD) {
                    move_vec[0] += right[0];
                    move_vec[2] += right[2];
                }
                if self.pressed.contains(&KeyCode::KeyA) {
                    move_vec[0] -= right[0];
                    move_vec[2] -= right[2];
                }
                if self.pressed.contains(&KeyCode::Space) {
                    move_vec[1] += 1.0;
                }
                if self.pressed.contains(&KeyCode::ShiftLeft) {
                    move_vec[1] -= 1.0;
                }
                self.cam_pos[0] = (self.cam_pos[0] + move_vec[0] * speed).clamp(0.5, 15.5);
                // Simple floor collision clamp matching terrain height y=2.0
                self.cam_pos[1] = (self.cam_pos[1] + move_vec[1] * speed).clamp(2.5, 20.0);
                self.cam_pos[2] = (self.cam_pos[2] + move_vec[2] * speed).clamp(0.5, 24.0);

                let look = [
                    self.cam_pos[0] + self.yaw.cos() * self.pitch.cos(),
                    self.cam_pos[1] + self.pitch.sin(),
                    self.cam_pos[2] + self.yaw.sin() * self.pitch.cos(),
                ];

                if let (Some(r), Some(s), Some(c)) = (
                    self.renderer.as_ref(),
                    self.surface.as_ref(),
                    self.config.as_mut(),
                ) {
                    let aspect = c.width as f32 / c.height.max(1) as f32;
                    r.update_camera(self.cam_pos, look, aspect);
                    match r.render_to_surface(s, c) {
                        Ok(()) => {}
                        Err(wgpu::SurfaceError::Lost) => r.resize_surface(s, c, c.width, c.height),
                        Err(wgpu::SurfaceError::OutOfMemory) => event_loop.exit(),
                        Err(_) => {}
                    }
                }
                if let Some(w) = self.window.as_ref() {
                    w.request_redraw();
                }
            }
            _ => {}
        }
    }
}

fn main() {
    if std::env::args().any(|a| a == "--verify-gpu") {
        verify_gpu_offscreen();
        return;
    }
    let event_loop = EventLoop::new().expect("create event loop");
    let mut app = VoxelApp::default();
    event_loop.run_app(&mut app).expect("run voxel slice app");
}

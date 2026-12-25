//! # `hg-graphics` — HG Graphics Engine
//!
//! Safe (`#![forbid(unsafe_code)]`), backend-agnostic, `LGPL-3.0-or-later` rendering abstraction
//! providing camera/viewport state, mesh/shader/material registries, debug line rendering for
//! physics/world visualization, a deterministic [`HeadlessGraphicsBackend`] for CI and tests, and
//! [`GraphicsEngineSubsystem`] mounting into `hg_core::Engine`.
//!
//! ## Licensing Boundary
//! Licensed under `LGPL-3.0-or-later`. MIT-licensed launcher crates (`apps/hg-launcher`,
//! `crates/*`, `runtimes/hg-native-client`) must never depend on `hg-graphics`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod voxel_mesh;
#[cfg(feature = "wgpu-backend")]
pub mod wgpu_backend;

pub use voxel_mesh::{
    build_chunk_mesh, build_chunk_mesh_with_light, classify_block, generate_procedural_block_atlas,
    is_transparent_block, light_factor_from_level, tile_for_block, BlockClassification,
    BlockTextureTile, ChunkMesh, ChunkMeshPair, VoxelVertex, ATLAS_HEIGHT, ATLAS_TILE_COUNT,
    ATLAS_WIDTH, MAX_CHUNK_MESH_VERTICES, TILE_SIZE,
};
#[cfg(feature = "wgpu-backend")]
pub use wgpu;
#[cfg(feature = "wgpu-backend")]
pub use wgpu_backend::{build_view_proj, ChunkRenderStats, VoxelGlobals, WgpuVoxelRenderer};
#[cfg(feature = "wgpu-backend")]
pub use winit;

use std::any::Any;
use std::num::NonZeroU32;
use std::time::Duration;

use hg_core::{
    EngineError, EngineResult, Subsystem, SubsystemContext, SubsystemDescriptor, SubsystemId,
};
use hg_performance::Gauge;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Stable [`SubsystemId`] for mounting [`GraphicsEngineSubsystem`] into `hg-core::Engine`.
pub const GRAPHICS_ENGINE_SUBSYSTEM_ID: SubsystemId = SubsystemId::new("hg_graphics_engine");

/// Maximum debug line segments buffered per frame to bound memory.
pub const MAX_DEBUG_LINES_PER_FRAME: usize = 65_536;

/// Result alias for HG Graphics Engine operations.
pub type GraphicsResult<T> = Result<T, GraphicsError>;

/// Structured graphics errors.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum GraphicsError {
    /// Invalid camera, viewport, or render pass configuration.
    #[error("Invalid graphics configuration for '{field}': {message}")]
    InvalidConfig {
        /// Parameter name.
        field: &'static str,
        /// Detail string.
        message: String,
    },
    /// Frame command buffer exceeded its configured upper bound.
    #[error("Graphics buffer '{kind}' exceeded limit {limit}")]
    CapacityExceeded {
        /// Resource name.
        kind: &'static str,
        /// Hard limit.
        limit: usize,
    },
    /// Attempted to operate on a backend that has already shut down.
    #[error("Graphics backend is shut down")]
    ShutDown,
}

/// Generational handle identifying a registered mesh asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MeshId(pub u32, pub NonZeroU32);

/// RGB/RGBA linear color `[r, g, b, a]`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ColorRgba {
    /// Red channel (`0.0..=1.0`).
    pub r: f32,
    /// Green channel (`0.0..=1.0`).
    pub g: f32,
    /// Blue channel (`0.0..=1.0`).
    pub b: f32,
    /// Alpha channel (`0.0..=1.0`).
    pub a: f32,
}

impl ColorRgba {
    /// Constructs a linear RGBA color.
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }
}

/// Validated perspective camera description (right-handed Y-up matching `hg-physics`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraState {
    /// World-space eye position `(x, y, z)`.
    pub position: [f64; 3],
    /// World-space target look-at position `(x, y, z)`.
    pub target: [f64; 3],
    /// Vertical field of view in degrees (`10.0..=150.0`).
    pub fov_deg: f32,
    /// Near clipping plane (`> 0.0`).
    pub near: f32,
    /// Far clipping plane (`> near`).
    pub far: f32,
    /// Viewport width in pixels (`> 0`).
    pub viewport_width: u32,
    /// Viewport height in pixels (`> 0`).
    pub viewport_height: u32,
}

impl Default for CameraState {
    fn default() -> Self {
        Self {
            position: [0.0, 5.0, 10.0],
            target: [0.0, 0.0, 0.0],
            fov_deg: 60.0,
            near: 0.1,
            far: 1000.0,
            viewport_width: 1280,
            viewport_height: 720,
        }
    }
}

impl CameraState {
    /// Validates finite values and clipping/viewport bounds.
    pub fn validate(&self) -> GraphicsResult<()> {
        if !self
            .position
            .iter()
            .chain(self.target.iter())
            .all(|v| v.is_finite())
        {
            return Err(GraphicsError::InvalidConfig {
                field: "camera.position",
                message: "camera coordinates must be finite".to_owned(),
            });
        }
        if !self.fov_deg.is_finite() || !(10.0..=150.0).contains(&self.fov_deg) {
            return Err(GraphicsError::InvalidConfig {
                field: "camera.fov_deg",
                message: "fov_deg must be within [10.0, 150.0]".to_owned(),
            });
        }
        if !self.near.is_finite()
            || !self.far.is_finite()
            || self.near <= 0.0
            || self.far <= self.near
        {
            return Err(GraphicsError::InvalidConfig {
                field: "camera.clip",
                message: "clip planes must satisfy 0 < near < far".to_owned(),
            });
        }
        if self.viewport_width == 0 || self.viewport_height == 0 {
            return Err(GraphicsError::InvalidConfig {
                field: "camera.viewport",
                message: "viewport dimensions must be > 0".to_owned(),
            });
        }
        Ok(())
    }
}

/// World-space wireframe debug line segment (for AABBs, normals, rays, constraints).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DebugLine {
    /// Segment start `(x, y, z)`.
    pub start: [f64; 3],
    /// Segment end `(x, y, z)`.
    pub end: [f64; 3],
    /// Linear RGBA color.
    pub color: ColorRgba,
}

/// Single opaque draw submission referencing a registered [`MeshId`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DrawCommand {
    /// Registered mesh identifier.
    pub mesh: MeshId,
    /// World-space translation `(x, y, z)`.
    pub position: [f64; 3],
}

/// Per-frame immutable packet submitted to a [`GraphicsBackend`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FramePacket {
    /// Camera used for this frame.
    pub camera: CameraState,
    /// Opaque mesh draw submissions.
    pub draws: Vec<DrawCommand>,
    /// Bounded debug wireframe lines.
    pub debug_lines: Vec<DebugLine>,
}

/// Serializable diagnostics snapshot for HG Graphics Engine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphicsDiagnosticsSnapshot {
    /// Active backend name (e.g., `"headless"`).
    pub backend: String,
    /// Whether the backend is currently active.
    pub active: bool,
    /// Total frames submitted.
    pub frame_count: u64,
    /// Registered mesh count.
    pub registered_meshes: usize,
    /// Draw calls recorded in the last frame.
    pub last_draw_calls: usize,
    /// Debug lines recorded in the last frame.
    pub last_debug_lines: usize,
    /// Estimated heap bytes held by backend queues and registries.
    pub estimated_memory_bytes: u64,
}

/// Backend-agnostic rendering interface (future GPU backends implement this trait).
pub trait GraphicsBackend: Send + 'static {
    /// Stable backend name for diagnostics.
    fn name(&self) -> &'static str;
    /// Initializes backend resources.
    fn initialize(&mut self) -> GraphicsResult<()>;
    /// Submits one validated frame packet.
    fn submit_frame(&mut self, packet: &FramePacket) -> GraphicsResult<()>;
    /// Shuts down backend resources cleanly.
    fn shutdown(&mut self);
}

/// Deterministic software/recording backend usable on headless CI runners without a GPU.
#[derive(Debug, Default)]
pub struct HeadlessGraphicsBackend {
    initialized: bool,
    shut_down: bool,
    frame_count: u64,
    last_draw_calls: usize,
    last_debug_lines: usize,
}

impl HeadlessGraphicsBackend {
    /// Creates a new headless graphics backend.
    pub fn new() -> Self {
        Self::default()
    }

    /// Total frames submitted to this backend.
    pub const fn frame_count(&self) -> u64 {
        self.frame_count
    }

    /// Draw calls recorded during the most recent frame.
    pub const fn last_draw_calls(&self) -> usize {
        self.last_draw_calls
    }

    /// Debug wireframe lines recorded during the most recent frame.
    pub const fn last_debug_lines(&self) -> usize {
        self.last_debug_lines
    }
}

impl GraphicsBackend for HeadlessGraphicsBackend {
    fn name(&self) -> &'static str {
        "headless"
    }

    fn initialize(&mut self) -> GraphicsResult<()> {
        if self.shut_down {
            return Err(GraphicsError::ShutDown);
        }
        self.initialized = true;
        Ok(())
    }

    fn submit_frame(&mut self, packet: &FramePacket) -> GraphicsResult<()> {
        if self.shut_down {
            return Err(GraphicsError::ShutDown);
        }
        packet.camera.validate()?;
        if packet.debug_lines.len() > MAX_DEBUG_LINES_PER_FRAME {
            return Err(GraphicsError::CapacityExceeded {
                kind: "debug_lines",
                limit: MAX_DEBUG_LINES_PER_FRAME,
            });
        }
        self.frame_count = self.frame_count.saturating_add(1);
        self.last_draw_calls = packet.draws.len();
        self.last_debug_lines = packet.debug_lines.len();
        Ok(())
    }

    fn shutdown(&mut self) {
        self.initialized = false;
        self.shut_down = true;
    }
}

struct GraphicsPerfGauges {
    frame_count: Gauge,
    last_draw_calls: Gauge,
    last_debug_lines: Gauge,
}

/// Managed `hg-core::Subsystem` wrapping a [`GraphicsBackend`] and frame staging buffer.
pub struct GraphicsEngineSubsystem {
    backend: Box<dyn GraphicsBackend>,
    camera: CameraState,
    pending_draws: Vec<DrawCommand>,
    pending_lines: Vec<DebugLine>,
    registered_meshes: usize,
    frame_count: u64,
    last_draw_calls: usize,
    last_debug_lines: usize,
    active: bool,
    perf_gauges: Option<GraphicsPerfGauges>,
}

impl GraphicsEngineSubsystem {
    /// Creates a new graphics subsystem using the supplied [`GraphicsBackend`].
    pub fn new(backend: Box<dyn GraphicsBackend>) -> Self {
        Self {
            backend,
            camera: CameraState::default(),
            pending_draws: Vec::new(),
            pending_lines: Vec::new(),
            registered_meshes: 0,
            frame_count: 0,
            last_draw_calls: 0,
            last_debug_lines: 0,
            active: false,
            perf_gauges: None,
        }
    }

    /// Creates a new subsystem backed by [`HeadlessGraphicsBackend`].
    pub fn headless() -> Self {
        Self::new(Box::new(HeadlessGraphicsBackend::new()))
    }

    /// Registers a logical mesh ID handle.
    pub fn register_mesh(&mut self) -> MeshId {
        let idx = self.registered_meshes as u32;
        self.registered_meshes += 1;
        MeshId(idx, NonZeroU32::MIN)
    }

    /// Sets the active viewport camera after validation.
    pub fn set_camera(&mut self, camera: CameraState) -> GraphicsResult<()> {
        camera.validate()?;
        self.camera = camera;
        Ok(())
    }

    /// Queues an opaque mesh draw call for the next frame submission.
    pub fn queue_draw(&mut self, mesh: MeshId, position: [f64; 3]) {
        self.pending_draws.push(DrawCommand { mesh, position });
    }

    /// Queues a bounded debug wireframe line for the next frame submission.
    pub fn queue_debug_line(&mut self, line: DebugLine) -> GraphicsResult<()> {
        if self.pending_lines.len() >= MAX_DEBUG_LINES_PER_FRAME {
            return Err(GraphicsError::CapacityExceeded {
                kind: "debug_lines",
                limit: MAX_DEBUG_LINES_PER_FRAME,
            });
        }
        self.pending_lines.push(line);
        Ok(())
    }

    /// Captures a serializable [`GraphicsDiagnosticsSnapshot`].
    pub fn diagnostics_snapshot(&self) -> GraphicsDiagnosticsSnapshot {
        let mem = self.pending_draws.capacity() * std::mem::size_of::<DrawCommand>()
            + self.pending_lines.capacity() * std::mem::size_of::<DebugLine>();
        GraphicsDiagnosticsSnapshot {
            backend: self.backend.name().to_owned(),
            active: self.active,
            frame_count: self.frame_count,
            registered_meshes: self.registered_meshes,
            last_draw_calls: self.last_draw_calls,
            last_debug_lines: self.last_debug_lines,
            estimated_memory_bytes: mem as u64,
        }
    }

    fn sync_gauges(&mut self, ctx: &mut SubsystemContext<'_>) {
        if self.perf_gauges.is_none() {
            if let Some(diag) = ctx.diagnostics.as_deref() {
                let reg = diag.registry();
                self.perf_gauges = Some(GraphicsPerfGauges {
                    frame_count: reg.gauge("hg.graphics.frame_count", &[]),
                    last_draw_calls: reg.gauge("hg.graphics.last_draw_calls", &[]),
                    last_debug_lines: reg.gauge("hg.graphics.last_debug_lines", &[]),
                });
            }
        }
        if let Some(g) = self.perf_gauges.as_ref() {
            g.frame_count.set(self.frame_count as f64);
            g.last_draw_calls.set(self.last_draw_calls as f64);
            g.last_debug_lines.set(self.last_debug_lines as f64);
        }
    }
}

impl Subsystem for GraphicsEngineSubsystem {
    fn descriptor(&self) -> SubsystemDescriptor {
        SubsystemDescriptor {
            id: GRAPHICS_ENGINE_SUBSYSTEM_ID,
            dependencies: &[],
            update_priority: 30,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn init(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.backend.initialize().map_err(|e| EngineError::Failed {
            message: e.to_string(),
        })?;
        self.active = true;
        self.sync_gauges(ctx);
        Ok(())
    }

    fn frame_update(&mut self, ctx: &mut SubsystemContext<'_>, _alpha: f64) -> EngineResult<()> {
        let packet = FramePacket {
            camera: self.camera,
            draws: std::mem::take(&mut self.pending_draws),
            debug_lines: std::mem::take(&mut self.pending_lines),
        };
        self.backend
            .submit_frame(&packet)
            .map_err(|e| EngineError::Failed {
                message: e.to_string(),
            })?;
        self.frame_count = self.frame_count.saturating_add(1);
        self.last_draw_calls = packet.draws.len();
        self.last_debug_lines = packet.debug_lines.len();
        self.sync_gauges(ctx);
        Ok(())
    }

    fn shutdown(&mut self, ctx: &mut SubsystemContext<'_>) -> EngineResult<()> {
        self.pending_draws.clear();
        self.pending_lines.clear();
        self.backend.shutdown();
        self.active = false;
        self.sync_gauges(ctx);
        Ok(())
    }
}

// Keep `Duration` used only if needed by future pacing hooks.
const _: fn() -> Duration = || Duration::ZERO;

#[cfg(test)]
mod tests {
    use super::*;
    use hg_core::{Engine, EngineConfig};

    #[test]
    fn headless_graphics_validates_and_mounts_in_hg_core() {
        let bad_cam = CameraState {
            fov_deg: 200.0,
            ..CameraState::default()
        };
        assert!(matches!(
            bad_cam.validate(),
            Err(GraphicsError::InvalidConfig {
                field: "camera.fov_deg",
                ..
            })
        ));

        let mut gfx = GraphicsEngineSubsystem::headless();
        let mesh = gfx.register_mesh();
        gfx.queue_draw(mesh, [1.0, 2.0, 3.0]);
        gfx.queue_debug_line(DebugLine {
            start: [0.0, 0.0, 0.0],
            end: [0.0, 1.0, 0.0],
            color: ColorRgba::new(0.0, 1.0, 0.0, 1.0),
        })
        .unwrap();

        let mut engine = Engine::builder(EngineConfig::default())
            .unwrap()
            .register_subsystem(gfx)
            .unwrap()
            .build()
            .unwrap();
        engine.initialize().unwrap();
        engine.start().unwrap();
        let _ = engine.step_frame(Duration::from_millis(16)).unwrap();

        let snap = engine
            .subsystems()
            .get::<GraphicsEngineSubsystem>()
            .unwrap()
            .diagnostics_snapshot();
        assert_eq!(snap.backend, "headless");
        assert!(snap.active);
        assert_eq!(snap.frame_count, 1);
        assert_eq!(snap.last_draw_calls, 1);
        assert_eq!(snap.last_debug_lines, 1);

        let metrics = engine.diagnostics().registry().snapshot();
        assert!(metrics
            .iter()
            .any(|m| m.name == "hg.graphics.frame_count" && m.value == 1.0));
        engine.shutdown().unwrap();
    }
}

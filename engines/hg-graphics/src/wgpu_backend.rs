//! Real GPU rendering backend powered by `wgpu 22.1` + `winit 0.30` (optional feature
//! `wgpu-backend`). Zero `unsafe` code.
//!
//! Provides:
//! - Hardware GPU adapter discovery and info reporting (e.g., AMD Radeon / Vulkan / DX12).
//! - Texture atlas upload, WGSL shader compilation, depth-tested 3D pipeline, and mesh buffers.
//! - Real offscreen GPU frame rendering + pixel readback verification ([`WgpuVoxelRenderer::render_offscreen_rgba`]).
//! - Live Windows presentation surface rendering with resize and surface-loss recovery.

use std::collections::BTreeMap;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;
use winit::window::Window;

use crate::voxel_mesh::{
    generate_procedural_block_atlas, ChunkMesh, ChunkMeshPair, VoxelVertex, ATLAS_HEIGHT,
    ATLAS_WIDTH,
};
use crate::{GraphicsError, GraphicsResult};

/// Summary telemetry for all GPU-resident voxel chunks.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ChunkRenderStats {
    /// Number of uploaded chunks currently resident on the GPU.
    pub visible_chunks: usize,
    /// Total opaque faces across resident chunks.
    pub opaque_faces: usize,
    /// Total transparent faces across resident chunks.
    pub transparent_faces: usize,
    /// Total GPU vertices across resident chunks.
    pub vertex_count: usize,
    /// Total GPU indices across resident chunks.
    pub index_count: usize,
}

struct GpuMeshSlice {
    vertex_buf: wgpu::Buffer,
    index_buf: wgpu::Buffer,
    vertex_count: usize,
    index_count: u32,
    face_count: usize,
}

struct GpuChunkBuffers {
    opaque: Option<GpuMeshSlice>,
    transparent: Option<GpuMeshSlice>,
}

/// Uniform block uploaded to the WGSL voxel shader.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable)]
pub struct VoxelGlobals {
    /// Column-major perspective view-projection matrix.
    pub view_proj: [[f32; 4]; 4],
    /// Normalized directional sun vector (`xyz`, `w = 0`).
    pub sun_dir: [f32; 4],
}

/// Builds a right-handed column-major perspective view-projection matrix (`wgpu` Z in `[0, 1]`).
pub fn build_view_proj(
    eye: [f32; 3],
    target: [f32; 3],
    aspect: f32,
    fov_y_rad: f32,
    near: f32,
    far: f32,
) -> [[f32; 4]; 4] {
    let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let norm = |a: [f32; 3]| {
        let len = dot(a, a).sqrt().max(1e-6);
        [a[0] / len, a[1] / len, a[2] / len]
    };

    let f = norm(sub(target, eye));
    let s = norm(cross(f, [0.0, 1.0, 0.0]));
    let u = cross(s, f);

    let view = [
        [s[0], u[0], -f[0], 0.0],
        [s[1], u[1], -f[1], 0.0],
        [s[2], u[2], -f[2], 0.0],
        [-dot(s, eye), -dot(u, eye), dot(f, eye), 1.0],
    ];
    let tan_half = (fov_y_rad * 0.5).tan().max(1e-4);
    let proj = [
        [1.0 / (aspect.max(0.1) * tan_half), 0.0, 0.0, 0.0],
        [0.0, 1.0 / tan_half, 0.0, 0.0],
        [0.0, 0.0, far / (near - far), -1.0],
        [0.0, 0.0, -(far * near) / (far - near), 0.0],
    ];

    let mut out = [[0.0_f32; 4]; 4];
    for c in 0..4 {
        for r in 0..4 {
            out[c][r] = (0..4).map(|k| proj[k][r] * view[c][k]).sum();
        }
    }
    out
}

/// Real `wgpu` textured 3D voxel renderer supporting both live surfaces and offscreen readback.
pub struct WgpuVoxelRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    transparent_pipeline: wgpu::RenderPipeline,
    bind_group: wgpu::BindGroup,
    atlas_tex: wgpu::Texture,
    globals_buf: wgpu::Buffer,
    vertex_buf: wgpu::Buffer,
    index_buf: wgpu::Buffer,
    index_count: u32,
    chunks: BTreeMap<(i32, i32), GpuChunkBuffers>,
    format: wgpu::TextureFormat,
    adapter_info: wgpu::AdapterInfo,
}

impl WgpuVoxelRenderer {
    /// Initializes a real GPU device, uploads the procedural block texture atlas, compiles the
    /// WGSL voxel shader, and uploads `initial_mesh`.
    pub fn new_offscreen(initial_mesh: &ChunkMesh) -> GraphicsResult<(Self, wgpu::Instance)> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .ok_or_else(|| GraphicsError::InvalidConfig {
            field: "wgpu_adapter",
            message: "no compatible GPU adapter found".to_owned(),
        })?;
        let renderer =
            Self::from_adapter(&adapter, wgpu::TextureFormat::Rgba8UnormSrgb, initial_mesh)?;
        Ok((renderer, instance))
    }

    /// Creates a real GPU renderer bound to a native `winit` window surface.
    pub fn new_for_window(
        window: Arc<Window>,
        initial_mesh: &ChunkMesh,
    ) -> GraphicsResult<(Self, wgpu::Surface<'static>, wgpu::SurfaceConfiguration)> {
        let size = window.inner_size();
        let instance = wgpu::Instance::default();
        let surface =
            instance
                .create_surface(window)
                .map_err(|e| GraphicsError::InvalidConfig {
                    field: "surface",
                    message: e.to_string(),
                })?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .ok_or_else(|| GraphicsError::InvalidConfig {
            field: "wgpu_adapter",
            message: "no GPU adapter compatible with window surface".to_owned(),
        })?;
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::is_srgb)
            .unwrap_or(caps.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: caps.alpha_modes[0],
            view_formats: Vec::new(),
            desired_maximum_frame_latency: 2,
        };
        let renderer = Self::from_adapter(&adapter, format, initial_mesh)?;
        surface.configure(&renderer.device, &config);
        Ok((renderer, surface, config))
    }

    fn from_adapter(
        adapter: &wgpu::Adapter,
        format: wgpu::TextureFormat,
        initial_mesh: &ChunkMesh,
    ) -> GraphicsResult<Self> {
        let adapter_info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("hg-voxel-device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::downlevel_defaults(),
                memory_hints: wgpu::MemoryHints::default(),
            },
            None,
        ))
        .map_err(|e| GraphicsError::InvalidConfig {
            field: "wgpu_device",
            message: e.to_string(),
        })?;

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("hg-voxel-shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shader.wgsl").into()),
        });

        let atlas_bytes = generate_procedural_block_atlas();
        let tex_size = wgpu::Extent3d {
            width: ATLAS_WIDTH,
            height: ATLAS_HEIGHT,
            depth_or_array_layers: 1,
        };
        let atlas_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hg-block-atlas"),
            size: tex_size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::ImageCopyTexture {
                texture: &atlas_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &atlas_bytes,
            wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(ATLAS_WIDTH * 4),
                rows_per_image: Some(ATLAS_HEIGHT),
            },
            tex_size,
        );
        let atlas_view = atlas_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let atlas_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("hg-block-sampler"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let init_globals = VoxelGlobals {
            view_proj: build_view_proj(
                [8.0, 7.0, 18.0],
                [8.0, 2.0, 8.0],
                16.0 / 9.0,
                60.0_f32.to_radians(),
                0.1,
                200.0,
            ),
            sun_dir: [0.45, 0.85, 0.35, 0.0],
        };
        let globals_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("hg-voxel-globals"),
            contents: bytemuck::bytes_of(&init_globals),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hg-voxel-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hg-voxel-bg"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&atlas_sampler),
                },
            ],
        });

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hg-voxel-layout"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });

        let vertex_attrs =
            wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hg-voxel-pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs_main",
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<VoxelVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &vertex_attrs,
                }],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs_main",
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: Some(wgpu::Face::Back),
                front_face: wgpu::FrontFace::Ccw,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        let transparent_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hg-voxel-transparent-pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs_main",
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<VoxelVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &vertex_attrs,
                }],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs_main",
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: Some(wgpu::Face::Back),
                front_face: wgpu::FrontFace::Ccw,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let vertex_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("hg-voxel-vb"),
            contents: bytemuck::cast_slice(&initial_mesh.vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let index_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("hg-voxel-ib"),
            contents: bytemuck::cast_slice(&initial_mesh.indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        Ok(Self {
            device,
            queue,
            pipeline,
            transparent_pipeline,
            bind_group,
            atlas_tex,
            globals_buf,
            vertex_buf,
            index_buf,
            index_count: initial_mesh.indices.len() as u32,
            chunks: BTreeMap::new(),
            format,
            adapter_info,
        })
    }

    /// Returns hardware adapter details (`name`, `backend`, `device_type`, `driver`).
    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.adapter_info
    }

    /// Uploads a replacement `ATLAS_WIDTH × ATLAS_HEIGHT` RGBA8 block texture atlas (e.g., from
    /// a validated user-supplied resource pack) without rebuilding pipelines.
    pub fn update_atlas_rgba(&self, rgba: &[u8]) -> GraphicsResult<()> {
        let expected = (ATLAS_WIDTH * ATLAS_HEIGHT * 4) as usize;
        if rgba.len() != expected {
            return Err(GraphicsError::InvalidConfig {
                field: "atlas_rgba",
                message: format!("expected {expected} bytes for {ATLAS_WIDTH}x{ATLAS_HEIGHT} RGBA8 atlas, got {}", rgba.len()),
            });
        }
        self.queue.write_texture(
            wgpu::ImageCopyTexture {
                texture: &self.atlas_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::ImageDataLayout {
                offset: 0,
                bytes_per_row: Some(ATLAS_WIDTH * 4),
                rows_per_image: Some(ATLAS_HEIGHT),
            },
            wgpu::Extent3d {
                width: ATLAS_WIDTH,
                height: ATLAS_HEIGHT,
                depth_or_array_layers: 1,
            },
        );
        Ok(())
    }

    /// Replaces the uploaded chunk mesh buffers on the GPU (e.g., when a block changes state).
    pub fn upload_mesh(&mut self, mesh: &ChunkMesh) {
        self.vertex_buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("hg-voxel-vb"),
                contents: bytemuck::cast_slice(&mesh.vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
        self.index_buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("hg-voxel-ib"),
                contents: bytemuck::cast_slice(&mesh.indices),
                usage: wgpu::BufferUsages::INDEX,
            });
        self.index_count = mesh.indices.len() as u32;
    }

    /// Uploads or replaces GPU buffers for a single chunk section `(cx, cz)`.
    pub fn upload_chunk_mesh(&mut self, coord: (i32, i32), pair: &ChunkMeshPair) {
        if pair.is_empty() {
            self.chunks.remove(&coord);
            return;
        }
        let make_slice = |m: &ChunkMesh, tag: &str| -> Option<GpuMeshSlice> {
            if m.indices.is_empty() {
                return None;
            }
            Some(GpuMeshSlice {
                vertex_buf: self
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some(tag),
                        contents: bytemuck::cast_slice(&m.vertices),
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
                index_buf: self
                    .device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some(tag),
                        contents: bytemuck::cast_slice(&m.indices),
                        usage: wgpu::BufferUsages::INDEX,
                    }),
                vertex_count: m.vertices.len(),
                index_count: m.indices.len() as u32,
                face_count: m.face_count,
            })
        };
        let buffers = GpuChunkBuffers {
            opaque: make_slice(&pair.opaque, "hg-chunk-opaque"),
            transparent: make_slice(&pair.transparent, "hg-chunk-transparent"),
        };
        self.chunks.insert(coord, buffers);
    }

    /// Releases GPU buffers belonging to chunk `(cx, cz)`.
    pub fn remove_chunk_mesh(&mut self, coord: (i32, i32)) -> bool {
        self.chunks.remove(&coord).is_some()
    }

    /// Releases all resident multi-chunk GPU buffers.
    pub fn clear_chunk_meshes(&mut self) {
        self.chunks.clear();
    }

    /// Returns telemetry across all uploaded multi-chunk GPU buffers.
    pub fn render_stats(&self) -> ChunkRenderStats {
        let mut stats = ChunkRenderStats {
            visible_chunks: self.chunks.len(),
            ..Default::default()
        };
        for c in self.chunks.values() {
            if let Some(op) = c.opaque.as_ref() {
                stats.opaque_faces += op.face_count;
                stats.vertex_count += op.vertex_count;
                stats.index_count += op.index_count as usize;
            }
            if let Some(tr) = c.transparent.as_ref() {
                stats.transparent_faces += tr.face_count;
                stats.vertex_count += tr.vertex_count;
                stats.index_count += tr.index_count as usize;
            }
        }
        stats
    }

    /// Updates camera uniform buffer.
    pub fn update_camera(&self, eye: [f32; 3], target: [f32; 3], aspect: f32) {
        let globals = VoxelGlobals {
            view_proj: build_view_proj(eye, target, aspect, 60.0_f32.to_radians(), 0.1, 200.0),
            sun_dir: [0.45, 0.85, 0.35, 0.0],
        };
        self.queue
            .write_buffer(&self.globals_buf, 0, bytemuck::bytes_of(&globals));
    }

    /// Reconfigures the window surface on resize or recovery.
    pub fn resize_surface(
        &self,
        surface: &wgpu::Surface<'_>,
        config: &mut wgpu::SurfaceConfiguration,
        width: u32,
        height: u32,
    ) {
        config.width = width.max(1);
        config.height = height.max(1);
        surface.configure(&self.device, config);
    }

    /// Renders and presents one real textured 3D frame to `surface`.
    pub fn render_to_surface(
        &self,
        surface: &wgpu::Surface<'_>,
        config: &wgpu::SurfaceConfiguration,
    ) -> Result<(), wgpu::SurfaceError> {
        let output = surface.get_current_texture()?;
        let color_view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let depth_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hg-depth"),
            size: wgpu::Extent3d {
                width: config.width.max(1),
                height: config.height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());
        self.encode_and_submit(&color_view, &depth_view);
        output.present();
        Ok(())
    }

    /// Renders a textured 3D frame offscreen on the real GPU and reads back RGBA8 pixels for
    /// deterministic hardware verification.
    pub fn render_offscreen_rgba(&self, width: u32, height: u32) -> GraphicsResult<Vec<u8>> {
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let unpadded = width * 4;
        let padded = unpadded.div_ceil(align) * align;

        let color_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hg-offscreen-color"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let depth_tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hg-offscreen-depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hg-offscreen-readback"),
            size: u64::from(padded * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });

        let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("hg-voxel-offscreen-enc"),
            });
        self.record_pass(&mut enc, &color_view, &depth_view);
        enc.copy_texture_to_buffer(
            wgpu::ImageCopyTexture {
                texture: &color_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::ImageCopyBuffer {
                buffer: &readback,
                layout: wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(Some(enc.finish()));

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv()
            .map_err(|e| GraphicsError::InvalidConfig {
                field: "readback",
                message: e.to_string(),
            })?
            .map_err(|e| GraphicsError::InvalidConfig {
                field: "readback",
                message: e.to_string(),
            })?;

        let mapped = slice.get_mapped_range();
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for row in 0..height as usize {
            let start = row * padded as usize;
            pixels.extend_from_slice(&mapped[start..start + unpadded as usize]);
        }
        drop(mapped);
        readback.unmap();
        Ok(pixels)
    }

    fn encode_and_submit(&self, color_view: &wgpu::TextureView, depth_view: &wgpu::TextureView) {
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("hg-voxel-enc"),
            });
        self.record_pass(&mut enc, color_view, depth_view);
        self.queue.submit(Some(enc.finish()));
    }

    fn record_pass(
        &self,
        enc: &mut wgpu::CommandEncoder,
        color_view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
    ) {
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("hg-voxel-pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.46,
                        g: 0.69,
                        b: 0.94,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        if self.chunks.is_empty() {
            if self.index_count > 0 {
                pass.set_vertex_buffer(0, self.vertex_buf.slice(..));
                pass.set_index_buffer(self.index_buf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..self.index_count, 0, 0..1);
            }
        } else {
            // Pass 1: opaque chunks with depth write enabled.
            for chunk in self.chunks.values() {
                if let Some(op) = chunk.opaque.as_ref() {
                    pass.set_vertex_buffer(0, op.vertex_buf.slice(..));
                    pass.set_index_buffer(op.index_buf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..op.index_count, 0, 0..1);
                }
            }
            // Pass 2: transparent chunks (water/glass) alpha-blended with depth write off.
            pass.set_pipeline(&self.transparent_pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            for chunk in self.chunks.values() {
                if let Some(tr) = chunk.transparent.as_ref() {
                    pass.set_vertex_buffer(0, tr.vertex_buf.slice(..));
                    pass.set_index_buffer(tr.index_buf.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..tr.index_count, 0, 0..1);
                }
            }
        }
    }
}

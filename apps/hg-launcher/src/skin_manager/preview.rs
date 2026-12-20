use egui::{Color32, ColorImage, Mesh, Painter, Pos2, Rect, TextureHandle, TextureOptions, Vec2};
use image::{Rgba, RgbaImage};
use std::path::Path;
use std::time::Instant;

/// Live performance metrics measured by the 3D skin preview renderer.
#[derive(Debug, Clone, Copy, Default)]
pub struct SkinPreviewMetrics {
    pub last_frame_time_ms: f32,
    pub avg_frame_time_ms: f32,
    pub fps: f32,
    pub triangle_count: usize,
    pub is_hardware_textured: bool,
    pub frames_rendered: u64,
}

/// Cached GPU texture and normalized RGBA data for the active/previewed skin.
pub struct SkinRenderCache {
    pub key: String,
    pub rgba: RgbaImage,
    pub texture: TextureHandle,
    /// Bitmask of overlay faces that contain at least one visible (alpha >= 16) pixel.
    /// Bits `group_idx * 6 + face_idx` for groups 0..6, faces 0..6 (36 bits).
    pub overlay_visible_mask: u64,
}

/// Interactive 3D Minecraft skin viewer state.
pub struct Skin3DPreviewState {
    pub yaw: f32,
    pub pitch: f32,
    pub target_yaw: f32,
    pub target_pitch: f32,
    pub walk_phase: f32,
    pub zoom: f32,
    pub target_zoom: f32,
    pub auto_rotate: bool,
    pub walk_animation: bool,
    pub show_outer_layer: bool,
    pub model_override: Option<String>, // None = use skin.model, Some("classic" | "slim")
    pub cache: Option<SkinRenderCache>,
    pub metrics: SkinPreviewMetrics,
    last_tick: Option<Instant>,
}

impl Default for Skin3DPreviewState {
    fn default() -> Self {
        Self {
            yaw: 0.42,
            pitch: 0.14,
            target_yaw: 0.42,
            target_pitch: 0.14,
            walk_phase: 0.0,
            zoom: 1.0,
            target_zoom: 1.0,
            auto_rotate: true,
            walk_animation: true,
            show_outer_layer: true,
            model_override: None,
            cache: None,
            metrics: SkinPreviewMetrics::default(),
            last_tick: None,
        }
    }
}

impl Skin3DPreviewState {
    pub fn reset_view(&mut self) {
        self.yaw = 0.42;
        self.pitch = 0.14;
        self.target_yaw = 0.42;
        self.target_pitch = 0.14;
        self.zoom = 1.0;
        self.target_zoom = 1.0;
        self.model_override = None;
    }

    pub fn snap_to(&mut self, yaw: f32, pitch: f32) {
        self.auto_rotate = false;
        self.target_yaw = yaw;
        self.target_pitch = pitch.clamp(-1.25, 1.25);
        self.yaw = self.target_yaw;
        self.pitch = self.target_pitch;
    }

    /// Advances smooth rotation, zoom, and walk animation using real delta time.
    /// Returns `true` if a repaint should be requested for continuous animation.
    pub fn step_animation(
        &mut self,
        dt_secs: f32,
        is_dragging: bool,
        reduced_motion: bool,
    ) -> bool {
        let dt = dt_secs.clamp(0.0, 0.05);
        let mut needs_repaint = false;

        if !reduced_motion && self.auto_rotate && !is_dragging {
            self.target_yaw += dt * 0.72;
            self.yaw = self.target_yaw;
            needs_repaint = true;
        } else if !reduced_motion {
            let yaw_diff = self.target_yaw - self.yaw;
            let pitch_diff = self.target_pitch - self.pitch;
            if yaw_diff.abs() > 0.0005 || pitch_diff.abs() > 0.0005 {
                let alpha = (dt * 18.0).min(1.0);
                self.yaw += yaw_diff * alpha;
                self.pitch += pitch_diff * alpha;
                needs_repaint = true;
            } else {
                self.yaw = self.target_yaw;
                self.pitch = self.target_pitch;
            }
        } else {
            self.yaw = self.target_yaw;
            self.pitch = self.target_pitch;
        }

        let zoom_diff = self.target_zoom - self.zoom;
        if !reduced_motion && zoom_diff.abs() > 0.001 {
            let alpha = (dt * 16.0).min(1.0);
            self.zoom += zoom_diff * alpha;
            needs_repaint = true;
        } else {
            self.zoom = self.target_zoom;
        }

        if !reduced_motion && self.walk_animation {
            self.walk_phase = (self.walk_phase + dt * 3.0) % std::f32::consts::TAU;
            needs_repaint = true;
        }

        needs_repaint
    }
}

pub fn load_skin_rgba(path: &Path) -> Option<RgbaImage> {
    let img = image::open(path).ok()?;
    Some(prepare_skin_rgba(&img.to_rgba8()))
}

pub fn load_skin_rgba_bytes(bytes: &[u8]) -> Option<RgbaImage> {
    let img = image::load_from_memory(bytes).ok()?;
    Some(prepare_skin_rgba(&img.to_rgba8()))
}

/// Normalizes 64x32 legacy skins to 64x64 with proper left-limb mirroring,
/// ensures inner skin regions are opaque (matching Minecraft), and preserves outer layer alpha.
pub fn prepare_skin_rgba(src: &RgbaImage) -> RgbaImage {
    let (w, h) = src.dimensions();
    let mut dst = if w == 64 && h == 32 {
        convert_legacy_64x32_to_64x64(src)
    } else if w == 64 && h == 64 {
        src.clone()
    } else {
        // Resize non-standard/HD skins with nearest neighbor to 64x64 for consistent UV layout
        image::imageops::resize(src, 64, 64, image::imageops::FilterType::Nearest)
    };

    // Inner body regions are always opaque in Minecraft's player renderer
    let inner_rects: [(u32, u32, u32, u32); 6] = [
        (0, 0, 32, 16),   // Head
        (0, 16, 16, 16),  // Right Leg
        (16, 16, 24, 16), // Torso
        (40, 16, 16, 16), // Right Arm
        (16, 48, 16, 16), // Left Leg
        (32, 48, 16, 16), // Left Arm
    ];
    for (rx, ry, rw, rh) in inner_rects {
        for y in ry..(ry + rh).min(64) {
            for x in rx..(rx + rw).min(64) {
                let p = dst.get_pixel(x, y);
                if p[3] < 255 {
                    let fixed = if p[3] == 0 {
                        Rgba([0, 0, 0, 255])
                    } else {
                        Rgba([p[0], p[1], p[2], 255])
                    };
                    dst.put_pixel(x, y, fixed);
                }
            }
        }
    }
    dst
}

fn convert_legacy_64x32_to_64x64(src: &RgbaImage) -> RgbaImage {
    let mut dst = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 0, 0]));
    for y in 0..32 {
        for x in 0..64 {
            dst.put_pixel(x, y, *src.get_pixel(x, y));
        }
    }
    // Mirror Right Leg (0,16,16,16) -> Left Leg (16,48)
    mirror_limb_region(src, &mut dst, 0, 16, 16, 48);
    // Mirror Right Arm (40,16,16,16) -> Left Arm (32,48)
    mirror_limb_region(src, &mut dst, 40, 16, 32, 48);
    dst
}

fn mirror_limb_region(src: &RgbaImage, dst: &mut RgbaImage, sx: u32, sy: u32, dx: u32, dy: u32) {
    // Top (4x4 at +4,+0) & Bottom (4x4 at +8,+0)
    copy_flipped_x(src, dst, sx + 4, sy, dx + 4, dy, 4, 4);
    copy_flipped_x(src, dst, sx + 8, sy, dx + 8, dy, 4, 4);
    // Outer (0,+4) <-> Inner (+8,+4) swapped and flipped
    copy_flipped_x(src, dst, sx, sy + 4, dx + 8, dy + 4, 4, 12);
    copy_flipped_x(src, dst, sx + 8, sy + 4, dx, dy + 4, 4, 12);
    // Front (+4,+4) and Back (+12,+4) flipped
    copy_flipped_x(src, dst, sx + 4, sy + 4, dx + 4, dy + 4, 4, 12);
    copy_flipped_x(src, dst, sx + 12, sy + 4, dx + 12, dy + 4, 4, 12);
}

#[allow(clippy::too_many_arguments)]
fn copy_flipped_x(
    src: &RgbaImage,
    dst: &mut RgbaImage,
    sx: u32,
    sy: u32,
    dx: u32,
    dy: u32,
    w: u32,
    h: u32,
) {
    for y in 0..h {
        for x in 0..w {
            let px = *src.get_pixel(sx + (w - 1 - x), sy + y);
            dst.put_pixel(dx + x, dy + y, px);
        }
    }
}

/// Builds a crisp 64x64 nearest-neighbor face+hat thumbnail for egui TextureHandle.
pub fn extract_face_thumbnail(img: &RgbaImage) -> ColorImage {
    let scale = 8usize;
    let size = 8 * scale;
    let mut pixels = vec![Color32::TRANSPARENT; size * size];
    for sy in 0..8usize {
        for sx in 0..8usize {
            let px = img.get_pixel((8 + sx) as u32, (8 + sy) as u32);
            let hat = if 40 + sx < img.width() as usize && 8 + sy < img.height() as usize {
                img.get_pixel((40 + sx) as u32, (8 + sy) as u32)
            } else {
                px
            };
            // Alpha-blend hat over face for accurate semi-transparent overlays
            let c = if hat[3] > 20 {
                let a = hat[3] as f32 / 255.0;
                let r = (hat[0] as f32 * a + px[0] as f32 * (1.0 - a)).round() as u8;
                let g = (hat[1] as f32 * a + px[1] as f32 * (1.0 - a)).round() as u8;
                let b = (hat[2] as f32 * a + px[2] as f32 * (1.0 - a)).round() as u8;
                Color32::from_rgba_unmultiplied(r, g, b, 255)
            } else {
                Color32::from_rgba_unmultiplied(px[0], px[1], px[2], 255)
            };
            for dy in 0..scale {
                for dx in 0..scale {
                    pixels[(sy * scale + dy) * size + (sx * scale + dx)] = c;
                }
            }
        }
    }
    ColorImage {
        size: [size, size],
        pixels,
    }
}

#[derive(Clone, Copy)]
struct Vec3 {
    x: f32,
    y: f32,
    z: f32,
}

impl Vec3 {
    const ZERO: Self = Self::new(0.0, 0.0, 0.0);
    #[inline]
    const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }
    #[inline]
    fn rotate_x(self, a: f32) -> Self {
        let (s, c) = a.sin_cos();
        Self::new(self.x, self.y * c - self.z * s, self.y * s + self.z * c)
    }
    #[inline]
    fn rotate_y(self, a: f32) -> Self {
        let (s, c) = a.sin_cos();
        Self::new(self.x * c + self.z * s, self.y, -self.x * s + self.z * c)
    }
}

#[derive(Clone, Copy)]
struct BoxLayerSpec {
    size: Vec3,
    uv: (u32, u32),
    dims: (u32, u32, u32), // (w, h, d) in skin pixels
}

#[derive(Clone, Copy)]
struct LimbGroup {
    group_idx: usize,
    pivot: Vec3,
    offset: Vec3,
    swing_x: f32,
    inner: BoxLayerSpec,
    outer: BoxLayerSpec,
}

fn build_player_rig(is_slim: bool, walk_phase: f32, walk_animation: bool) -> [LimbGroup; 6] {
    let arm_w = if is_slim { 3.0 } else { 4.0 };
    let arm_tex_w = if is_slim { 3 } else { 4 };
    let swing = if walk_animation {
        walk_phase.sin() * 0.45
    } else {
        0.0
    };

    // Exact Minecraft ModelPart dilation: Hat = +0.5/side (+1.0 total), body/limbs = +0.25/side (+0.5 total)
    let hat_inf = 1.0_f32;
    let body_inf = 0.5_f32;

    [
        // 0: Head + Hat
        LimbGroup {
            group_idx: 0,
            pivot: Vec3::new(0.0, 6.0, 0.0),
            offset: Vec3::new(0.0, 4.0, 0.0),
            swing_x: 0.0,
            inner: BoxLayerSpec {
                size: Vec3::new(8.0, 8.0, 8.0),
                uv: (0, 0),
                dims: (8, 8, 8),
            },
            outer: BoxLayerSpec {
                size: Vec3::new(8.0 + hat_inf, 8.0 + hat_inf, 8.0 + hat_inf),
                uv: (32, 0),
                dims: (8, 8, 8),
            },
        },
        // 1: Torso + Jacket
        LimbGroup {
            group_idx: 1,
            pivot: Vec3::new(0.0, 0.0, 0.0),
            offset: Vec3::new(0.0, 0.0, 0.0),
            swing_x: 0.0,
            inner: BoxLayerSpec {
                size: Vec3::new(8.0, 12.0, 4.0),
                uv: (16, 16),
                dims: (8, 12, 4),
            },
            outer: BoxLayerSpec {
                size: Vec3::new(8.0 + body_inf, 12.0 + body_inf, 4.0 + body_inf),
                uv: (16, 32),
                dims: (8, 12, 4),
            },
        },
        // 2: Right Arm + Right Sleeve
        LimbGroup {
            group_idx: 2,
            pivot: Vec3::new(-(4.0 + arm_w * 0.5), 4.0, 0.0),
            offset: Vec3::new(0.0, -4.0, 0.0),
            swing_x: swing,
            inner: BoxLayerSpec {
                size: Vec3::new(arm_w, 12.0, 4.0),
                uv: (40, 16),
                dims: (arm_tex_w, 12, 4),
            },
            outer: BoxLayerSpec {
                size: Vec3::new(arm_w + body_inf, 12.0 + body_inf, 4.0 + body_inf),
                uv: (40, 32),
                dims: (arm_tex_w, 12, 4),
            },
        },
        // 3: Left Arm + Left Sleeve
        LimbGroup {
            group_idx: 3,
            pivot: Vec3::new(4.0 + arm_w * 0.5, 4.0, 0.0),
            offset: Vec3::new(0.0, -4.0, 0.0),
            swing_x: -swing,
            inner: BoxLayerSpec {
                size: Vec3::new(arm_w, 12.0, 4.0),
                uv: (32, 48),
                dims: (arm_tex_w, 12, 4),
            },
            outer: BoxLayerSpec {
                size: Vec3::new(arm_w + body_inf, 12.0 + body_inf, 4.0 + body_inf),
                uv: (48, 48),
                dims: (arm_tex_w, 12, 4),
            },
        },
        // 4: Right Leg + Right Pants
        LimbGroup {
            group_idx: 4,
            pivot: Vec3::new(-2.0, -6.0, 0.0),
            offset: Vec3::new(0.0, -6.0, 0.0),
            swing_x: -swing,
            inner: BoxLayerSpec {
                size: Vec3::new(4.0, 12.0, 4.0),
                uv: (0, 16),
                dims: (4, 12, 4),
            },
            outer: BoxLayerSpec {
                size: Vec3::new(4.0 + body_inf, 12.0 + body_inf, 4.0 + body_inf),
                uv: (0, 32),
                dims: (4, 12, 4),
            },
        },
        // 5: Left Leg + Left Pants
        LimbGroup {
            group_idx: 5,
            pivot: Vec3::new(2.0, -6.0, 0.0),
            offset: Vec3::new(0.0, -6.0, 0.0),
            swing_x: swing,
            inner: BoxLayerSpec {
                size: Vec3::new(4.0, 12.0, 4.0),
                uv: (16, 48),
                dims: (4, 12, 4),
            },
            outer: BoxLayerSpec {
                size: Vec3::new(4.0 + body_inf, 12.0 + body_inf, 4.0 + body_inf),
                uv: (0, 48),
                dims: (4, 12, 4),
            },
        },
    ]
}

#[inline]
fn box_faces(spec: &BoxLayerSpec) -> [([Vec3; 4], u32, u32, u32, u32, f32); 6] {
    let hx = spec.size.x * 0.5;
    let hy = spec.size.y * 0.5;
    let hz = spec.size.z * 0.5;
    let (u, v) = spec.uv;
    let (tw, th, td) = spec.dims;
    [
        // 0: Front (+Z)
        (
            [
                Vec3::new(-hx, hy, hz),
                Vec3::new(hx, hy, hz),
                Vec3::new(hx, -hy, hz),
                Vec3::new(-hx, -hy, hz),
            ],
            u + td,
            v + td,
            tw,
            th,
            1.0,
        ),
        // 1: Back (-Z)
        (
            [
                Vec3::new(hx, hy, -hz),
                Vec3::new(-hx, hy, -hz),
                Vec3::new(-hx, -hy, -hz),
                Vec3::new(hx, -hy, -hz),
            ],
            u + td + tw + td,
            v + td,
            tw,
            th,
            0.82,
        ),
        // 2: Right (-X)
        (
            [
                Vec3::new(-hx, hy, -hz),
                Vec3::new(-hx, hy, hz),
                Vec3::new(-hx, -hy, hz),
                Vec3::new(-hx, -hy, -hz),
            ],
            u,
            v + td,
            td,
            th,
            0.90,
        ),
        // 3: Left (+X)
        (
            [
                Vec3::new(hx, hy, hz),
                Vec3::new(hx, hy, -hz),
                Vec3::new(hx, -hy, -hz),
                Vec3::new(hx, -hy, hz),
            ],
            u + td + tw,
            v + td,
            td,
            th,
            0.90,
        ),
        // 4: Top (+Y)
        (
            [
                Vec3::new(-hx, hy, -hz),
                Vec3::new(hx, hy, -hz),
                Vec3::new(hx, hy, hz),
                Vec3::new(-hx, hy, hz),
            ],
            u + td,
            v,
            tw,
            td,
            1.0,
        ),
        // 5: Bottom (-Y)
        (
            [
                Vec3::new(-hx, -hy, hz),
                Vec3::new(hx, -hy, hz),
                Vec3::new(hx, -hy, -hz),
                Vec3::new(-hx, -hy, -hz),
            ],
            u + td + tw,
            v,
            tw,
            td,
            0.74,
        ),
    ]
}

fn compute_overlay_visible_mask(img: &RgbaImage, is_slim: bool) -> u64 {
    let rig = build_player_rig(is_slim, 0.0, false);
    let mut mask = 0u64;
    for group in &rig {
        let faces = box_faces(&group.outer);
        for (face_idx, (_corners, su, sv, sw, sh, _shade)) in faces.iter().enumerate() {
            let mut has_pixel = false;
            for py in 0..*sh {
                for px in 0..*sw {
                    let x = (su + px).min(img.width().saturating_sub(1));
                    let y = (sv + py).min(img.height().saturating_sub(1));
                    if img.get_pixel(x, y)[3] >= 16 {
                        has_pixel = true;
                        break;
                    }
                }
                if has_pixel {
                    break;
                }
            }
            if has_pixel {
                mask |= 1u64 << (group.group_idx * 6 + face_idx);
            }
        }
    }
    mask
}

fn ensure_skin_cache<'a>(
    ctx: &egui::Context,
    state: &'a mut Skin3DPreviewState,
    cache_key: &str,
    is_slim: bool,
    loader: impl FnOnce() -> Option<RgbaImage>,
) -> Option<&'a SkinRenderCache> {
    let full_key = format!("{cache_key}:{}", if is_slim { "slim" } else { "classic" });
    let needs_reload = state
        .cache
        .as_ref()
        .map(|c| c.key != full_key)
        .unwrap_or(true);
    if needs_reload {
        let rgba = loader()?;
        let overlay_visible_mask = compute_overlay_visible_mask(&rgba, is_slim);
        let color_img = ColorImage::from_rgba_unmultiplied(
            [rgba.width() as usize, rgba.height() as usize],
            rgba.as_raw(),
        );
        let texture = ctx.load_texture(
            format!("hg_skin3d_{full_key}"),
            color_img,
            TextureOptions::NEAREST,
        );
        state.cache = Some(SkinRenderCache {
            key: full_key,
            rgba,
            texture,
            overlay_visible_mask,
        });
    }
    state.cache.as_ref()
}

/// Renders the 3D Minecraft character using a cached GPU texture (`TextureOptions::NEAREST`)
/// and a perspective-projected 12-box mesh (zero pixel grid cracks, ~144 triangles max).
pub fn paint_3d_skin_cached(
    ctx: &egui::Context,
    painter: &Painter,
    rect: Rect,
    cache_key: &str,
    loader: impl FnOnce() -> Option<RgbaImage>,
    is_slim: bool,
    state: &mut Skin3DPreviewState,
) -> bool {
    let frame_start = Instant::now();
    let tex_id;
    let overlay_mask;
    {
        let Some(cached) = ensure_skin_cache(ctx, state, cache_key, is_slim, loader) else {
            return false;
        };
        tex_id = cached.texture.id();
        overlay_mask = cached.overlay_visible_mask;
    }

    let tri_count = render_textured_rig(painter, rect, tex_id, overlay_mask, is_slim, state);

    let render_ms = frame_start.elapsed().as_secs_f32() * 1000.0;
    let now = Instant::now();
    let frame_delta_ms = state
        .last_tick
        .map(|prev| (now - prev).as_secs_f32() * 1000.0)
        .unwrap_or(16.67);
    state.last_tick = Some(now);
    let prev_avg = if state.metrics.avg_frame_time_ms > 0.0 {
        state.metrics.avg_frame_time_ms
    } else {
        render_ms
    };
    state.metrics.last_frame_time_ms = render_ms;
    state.metrics.avg_frame_time_ms = prev_avg * 0.85 + render_ms * 0.15;
    if frame_delta_ms <= 100.0 {
        let inst_fps = (1000.0 / frame_delta_ms.max(0.5)).clamp(1.0, 240.0);
        state.metrics.fps = if state.metrics.fps > 0.0 {
            state.metrics.fps * 0.8 + inst_fps * 0.2
        } else {
            inst_fps
        };
    }
    state.metrics.triangle_count = tri_count;
    state.metrics.is_hardware_textured = true;
    state.metrics.frames_rendered = state.metrics.frames_rendered.saturating_add(1);
    true
}

/// Direct-image 3D skin painter (uploads/caches texture automatically via `painter.ctx()`).
pub fn paint_3d_skin(
    painter: &Painter,
    rect: Rect,
    skin: &RgbaImage,
    is_slim: bool,
    state: &Skin3DPreviewState,
) {
    let prepared = prepare_skin_rgba(skin);
    let overlay_mask = compute_overlay_visible_mask(&prepared, is_slim);
    let color_img = ColorImage::from_rgba_unmultiplied(
        [prepared.width() as usize, prepared.height() as usize],
        prepared.as_raw(),
    );
    let tex = painter
        .ctx()
        .load_texture("hg_skin3d_direct", color_img, TextureOptions::NEAREST);
    let _ = render_textured_rig(painter, rect, tex.id(), overlay_mask, is_slim, state);
}

fn render_textured_rig(
    painter: &Painter,
    rect: Rect,
    texture_id: egui::TextureId,
    overlay_visible_mask: u64,
    is_slim: bool,
    state: &Skin3DPreviewState,
) -> usize {
    if rect.width() < 8.0 || rect.height() < 8.0 {
        return 0;
    }

    let rig = build_player_rig(is_slim, state.walk_phase, state.walk_animation);
    let scale = (rect.height() / 36.0).min(rect.width() / 24.0) * state.zoom.clamp(0.55, 2.2);
    let center_2d = rect.center() + Vec2::new(0.0, 2.0 * scale);
    const CAM_DIST: f32 = 76.0;

    let transform_pt = |local: Vec3, part_offset: Vec3, pivot: Vec3, swing_x: f32| -> Vec3 {
        let swung = Vec3::new(
            local.x + part_offset.x,
            local.y + part_offset.y,
            local.z + part_offset.z,
        )
        .rotate_x(swing_x);
        Vec3::new(swung.x + pivot.x, swung.y + pivot.y, swung.z + pivot.z)
            .rotate_y(state.yaw)
            .rotate_x(state.pitch)
    };

    let project_pt = |wp: Vec3| -> Pos2 {
        let denom = (CAM_DIST - wp.z).max(8.0);
        let persp = CAM_DIST / denom;
        Pos2::new(
            center_2d.x + wp.x * scale * persp,
            center_2d.y - wp.y * scale * persp,
        )
    };

    // Depth-sort the 6 body-part groups by their transformed center Z (farthest first)
    let mut order: [(f32, usize); 6] = [0, 1, 2, 3, 4, 5].map(|idx| {
        let g = &rig[idx];
        let c = transform_pt(Vec3::ZERO, g.offset, g.pivot, g.swing_x);
        (c.z, idx)
    });
    order.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    let mut mesh = Mesh::with_texture(texture_id);
    const TEX_SIZE: f32 = 64.0;
    const UV_EPS: f32 = 0.002 / TEX_SIZE;

    let push_face = |mesh: &mut Mesh,
                     pts: [Pos2; 4],
                     su: u32,
                     sv: u32,
                     sw: u32,
                     sh: u32,
                     shade: f32,
                     flip_winding: bool| {
        let u0 = su as f32 / TEX_SIZE + UV_EPS;
        let u1 = (su + sw) as f32 / TEX_SIZE - UV_EPS;
        let v0 = sv as f32 / TEX_SIZE + UV_EPS;
        let v1 = (sv + sh) as f32 / TEX_SIZE - UV_EPS;
        let c = (shade.clamp(0.0, 1.0) * 255.0).round() as u8;
        let tint = Color32::from_rgb(c, c, c);
        let base = mesh.vertices.len() as u32;
        mesh.vertices.push(egui::epaint::Vertex {
            pos: pts[0],
            uv: egui::pos2(u0, v0),
            color: tint,
        });
        mesh.vertices.push(egui::epaint::Vertex {
            pos: pts[1],
            uv: egui::pos2(u1, v0),
            color: tint,
        });
        mesh.vertices.push(egui::epaint::Vertex {
            pos: pts[2],
            uv: egui::pos2(u1, v1),
            color: tint,
        });
        mesh.vertices.push(egui::epaint::Vertex {
            pos: pts[3],
            uv: egui::pos2(u0, v1),
            color: tint,
        });
        if flip_winding {
            mesh.indices
                .extend_from_slice(&[base, base + 2, base + 1, base, base + 3, base + 2]);
        } else {
            mesh.indices
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    };

    for &(_, idx) in &order {
        let g = &rig[idx];

        // 1. Back-facing outer overlay faces (visible through transparent front overlay pixels)
        if state.show_outer_layer {
            for (face_idx, (corners, su, sv, sw, sh, shade)) in
                box_faces(&g.outer).iter().enumerate()
            {
                if (overlay_visible_mask & (1u64 << (g.group_idx * 6 + face_idx))) == 0 {
                    continue;
                }
                let pts =
                    corners.map(|c| project_pt(transform_pt(c, g.offset, g.pivot, g.swing_x)));
                let cross = (pts[1].x - pts[0].x) * (pts[2].y - pts[0].y)
                    - (pts[1].y - pts[0].y) * (pts[2].x - pts[0].x);
                if cross < 0.0 {
                    push_face(&mut mesh, pts, *su, *sv, *sw, *sh, shade * 0.72, true);
                }
            }
        }

        // 2. Front-facing inner body faces (opaque)
        for (corners, su, sv, sw, sh, shade) in box_faces(&g.inner) {
            let pts = corners.map(|c| project_pt(transform_pt(c, g.offset, g.pivot, g.swing_x)));
            let cross = (pts[1].x - pts[0].x) * (pts[2].y - pts[0].y)
                - (pts[1].y - pts[0].y) * (pts[2].x - pts[0].x);
            if cross > 0.0 {
                push_face(&mut mesh, pts, su, sv, sw, sh, shade, false);
            }
        }

        // 3. Front-facing outer overlay faces (alpha-blended cleanly over inner body)
        if state.show_outer_layer {
            for (face_idx, (corners, su, sv, sw, sh, shade)) in
                box_faces(&g.outer).iter().enumerate()
            {
                if (overlay_visible_mask & (1u64 << (g.group_idx * 6 + face_idx))) == 0 {
                    continue;
                }
                let pts =
                    corners.map(|c| project_pt(transform_pt(c, g.offset, g.pivot, g.swing_x)));
                let cross = (pts[1].x - pts[0].x) * (pts[2].y - pts[0].y)
                    - (pts[1].y - pts[0].y) * (pts[2].x - pts[0].x);
                if cross > 0.0 {
                    push_face(&mut mesh, pts, *su, *sv, *sw, *sh, *shade, false);
                }
            }
        }
    }

    let tri_count = mesh.indices.len() / 3;
    painter.add(egui::Shape::mesh(mesh));
    tri_count
}

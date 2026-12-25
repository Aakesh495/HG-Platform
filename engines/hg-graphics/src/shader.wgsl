// Original HG Graphics WGSL shader for textured, directionally lit 3D voxel blocks
// with stored per-vertex light modulation (`BlockLight` / `SkyLight`).

struct Globals {
    view_proj: mat4x4<f32>,
    sun_dir: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var atlas_tex: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;

struct VsIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) light: f32,
};

struct VsOut {
    @builtin(position) clip_pos: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) light: f32,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    out.clip_pos = globals.view_proj * vec4<f32>(in.position, 1.0);
    out.normal = in.normal;
    out.uv = in.uv;
    out.light = in.light;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let albedo = textureSample(atlas_tex, atlas_sampler, in.uv);
    let n = normalize(in.normal);
    let l = normalize(globals.sun_dir.xyz);
    let diff = max(dot(n, l), 0.0);
    let ambient = 0.42;
    let sun_term = clamp(ambient + diff * 0.65, 0.0, 1.15);
    let stored_light = clamp(in.light, 0.08, 1.0);
    return vec4<f32>(albedo.rgb * sun_term * stored_light, albedo.a);
}

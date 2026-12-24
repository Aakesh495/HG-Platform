//! 3D spatial audio math: listener, attenuation models, stereo panning, Doppler, and occlusion port.
//!
//! Coordinate convention matches `hg-physics` and `hg-entity`: right-handed Y-up (`m`, `m/s`).

use serde::{Deserialize, Serialize};

/// Speed of sound in dry air at 20°C (`m/s`).
pub const SPEED_OF_SOUND: f64 = 343.0;

/// Distance attenuation curve governing 3D volume falloff.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttenuationModel {
    /// Linear falloff from `1.0` at `ref_distance` to `0.0` at `max_distance`.
    Linear,
    /// Physically inspired inverse-distance falloff (**default**).
    #[default]
    Inverse,
    /// Exponential rolloff `((d / ref)^(-rolloff))`.
    Exponential,
}

/// Active audio listener transform and velocity (multiple-listener policy: one active listener).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenerState {
    /// World-space position in meters.
    pub position: [f64; 3],
    /// Unit forward look direction.
    pub forward: [f64; 3],
    /// Unit up direction.
    pub up: [f64; 3],
    /// World-space linear velocity (`m/s`) used for Doppler shift.
    pub velocity: [f64; 3],
}

impl Default for ListenerState {
    fn default() -> Self {
        Self {
            position: [0.0, 0.0, 0.0],
            forward: [0.0, 0.0, -1.0],
            up: [0.0, 1.0, 0.0],
            velocity: [0.0, 0.0, 0.0],
        }
    }
}

impl ListenerState {
    /// Computes the listener's right basis vector (`forward × up`).
    pub fn right(&self) -> [f64; 3] {
        let f = self.forward;
        let u = self.up;
        let r = [
            f[1] * u[2] - f[2] * u[1],
            f[2] * u[0] - f[0] * u[2],
            f[0] * u[1] - f[1] * u[0],
        ];
        normalize_or(r, [1.0, 0.0, 0.0])
    }
}

/// Per-source 3D spatialization configuration.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpatialParams {
    /// World-space source position (`m`).
    pub position: [f64; 3],
    /// World-space source velocity (`m/s`) for Doppler effect.
    pub velocity: [f64; 3],
    /// Reference distance where attenuation equals `1.0` (`> 0.0`).
    pub ref_distance: f32,
    /// Maximum audible distance (`> ref_distance`).
    pub max_distance: f32,
    /// Rolloff intensity multiplier (`>= 0.0`).
    pub rolloff: f32,
    /// Selected distance attenuation curve.
    pub attenuation: AttenuationModel,
    /// Doppler intensity (`0.0` disables, `1.0` physical).
    pub doppler_factor: f32,
    /// External occlusion multiplier computed outside the callback (`0.0` blocked .. `1.0` clear).
    pub occlusion_gain: f32,
}

impl Default for SpatialParams {
    fn default() -> Self {
        Self {
            position: [0.0, 0.0, 0.0],
            velocity: [0.0, 0.0, 0.0],
            ref_distance: 1.0,
            max_distance: 64.0,
            rolloff: 1.0,
            attenuation: AttenuationModel::Inverse,
            doppler_factor: 1.0,
            occlusion_gain: 1.0,
        }
    }
}

/// Computed real-time gain, stereo pan, and Doppler pitch ratio for a 3D source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpatialMixResult {
    /// Final linear attenuation gain in `[0.0, 1.0]`.
    pub gain: f32,
    /// Equal-power stereo pan in `[-1.0, 1.0]`.
    pub pan: f32,
    /// Doppler pitch multiplier clamped safely to `[0.5, 2.0]`.
    pub doppler_pitch: f32,
}

/// Evaluates distance attenuation, stereo panning, and Doppler shift without allocations.
pub fn compute_spatial_mix(listener: &ListenerState, src: &SpatialParams) -> SpatialMixResult {
    let to_src = [
        src.position[0] - listener.position[0],
        src.position[1] - listener.position[1],
        src.position[2] - listener.position[2],
    ];
    let dist_sq = to_src[0] * to_src[0] + to_src[1] * to_src[1] + to_src[2] * to_src[2];
    let dist = dist_sq.sqrt();
    let ref_d = src.ref_distance.max(0.01) as f64;
    let max_d = src.max_distance.max(ref_d as f32 + 0.01) as f64;
    let rolloff = src.rolloff.max(0.0) as f64;

    let raw_gain = if dist <= ref_d {
        1.0
    } else if dist >= max_d {
        0.0
    } else {
        match src.attenuation {
            AttenuationModel::Linear => 1.0 - rolloff * (dist - ref_d) / (max_d - ref_d),
            AttenuationModel::Inverse => ref_d / (ref_d + rolloff * (dist - ref_d)),
            AttenuationModel::Exponential => (dist / ref_d).powf(-rolloff),
        }
    };
    let gain = (raw_gain.clamp(0.0, 1.0) as f32) * src.occlusion_gain.clamp(0.0, 1.0);

    let right = listener.right();
    let pan = if dist > 1e-6 {
        let dir = [to_src[0] / dist, to_src[1] / dist, to_src[2] / dist];
        let dot = dir[0] * right[0] + dir[1] * right[1] + dir[2] * right[2];
        dot.clamp(-1.0, 1.0) as f32
    } else {
        0.0
    };

    let doppler_pitch = if src.doppler_factor > 0.0 && dist > 1e-6 {
        let dir = [to_src[0] / dist, to_src[1] / dist, to_src[2] / dist];
        // Radial velocities positive when moving away from each other along listener->source.
        let v_src = src.velocity[0] * dir[0] + src.velocity[1] * dir[1] + src.velocity[2] * dir[2];
        let v_lis = listener.velocity[0] * dir[0]
            + listener.velocity[1] * dir[1]
            + listener.velocity[2] * dir[2];
        let k = src.doppler_factor.clamp(0.0, 2.0) as f64;
        let num = (SPEED_OF_SOUND - k * v_lis).clamp(SPEED_OF_SOUND * 0.25, SPEED_OF_SOUND * 2.0);
        let den = (SPEED_OF_SOUND + k * v_src).clamp(SPEED_OF_SOUND * 0.25, SPEED_OF_SOUND * 2.0);
        (num / den).clamp(0.5, 2.0) as f32
    } else {
        1.0
    };

    SpatialMixResult {
        gain: if gain.is_finite() { gain } else { 0.0 },
        pan: if pan.is_finite() { pan } else { 0.0 },
        doppler_pitch: if doppler_pitch.is_finite() {
            doppler_pitch
        } else {
            1.0
        },
    }
}

/// Optional occlusion query port allowing HG Physics (or custom geometry) to report
/// line-of-sight attenuation without making `hg-audio` depend on `hg-physics` at runtime.
pub trait OcclusionProvider {
    /// Returns linear occlusion multiplier in `[0.0, 1.0]` (`1.0` = unobstructed).
    fn occlusion_between(&mut self, listener_pos: [f64; 3], source_pos: [f64; 3]) -> f32;
}

fn normalize_or(v: [f64; 3], fallback: [f64; 3]) -> [f64; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len.is_finite() && len > 1e-9 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        fallback
    }
}

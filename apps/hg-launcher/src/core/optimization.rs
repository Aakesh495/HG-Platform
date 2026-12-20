use crate::database::models::PerformanceMode;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PerformancePresetInfo {
    pub mode: PerformanceMode,
    pub title: String,
    pub summary: String,
    pub render_distance: u32,
    pub simulation_distance: u32,
    pub entity_distance_scaling: String,
    pub max_fps: u32,
    pub clouds: String,
    pub particles: String,
    pub recommended_mods: Vec<String>,
}

pub fn build_performance_presets() -> Vec<PerformancePresetInfo> {
    vec![
        PerformancePresetInfo {
            mode: PerformanceMode::MaxFps,
            title: "Maximum FPS".to_string(),
            summary: "Prioritizes highest frame rate and lowest frame-time variance (8-chunk render distance, fast graphics, minimal particles).".to_string(),
            render_distance: 8,
            simulation_distance: 6,
            entity_distance_scaling: "0.75".to_string(),
            max_fps: 260,
            clouds: "false".to_string(),
            particles: "2".to_string(),
            recommended_mods: vec!["Sodium".into(), "Lithium".into(), "FerriteCore".into()],
        },
        PerformancePresetInfo {
            mode: PerformanceMode::Balanced,
            title: "Balanced Performance".to_string(),
            summary: "Smooth 12-chunk gameplay with balanced visuals and low memory overhead.".to_string(),
            render_distance: 12,
            simulation_distance: 8,
            entity_distance_scaling: "1.0".to_string(),
            max_fps: 144,
            clouds: "fast".to_string(),
            particles: "1".to_string(),
            recommended_mods: vec!["Sodium".into(), "Lithium".into(), "FerriteCore".into()],
        },
        PerformancePresetInfo {
            mode: PerformanceMode::VisualQuality,
            title: "Visual Quality".to_string(),
            summary: "Prioritizes 16-chunk render distance, smooth lighting, biome blending, and Iris shader support.".to_string(),
            render_distance: 16,
            simulation_distance: 10,
            entity_distance_scaling: "1.25".to_string(),
            max_fps: 120,
            clouds: "true".to_string(),
            particles: "0".to_string(),
            recommended_mods: vec!["Sodium".into(), "Lithium".into(), "FerriteCore".into()],
        },
        PerformancePresetInfo {
            mode: PerformanceMode::IgpuMode,
            title: "Integrated GPU Mode".to_string(),
            summary: "Tuned for Intel UHD/Iris & AMD Radeon iGPUs: 8-chunk render, reduced entity distance, shaders off by default.".to_string(),
            render_distance: 8,
            simulation_distance: 6,
            entity_distance_scaling: "0.75".to_string(),
            max_fps: 120,
            clouds: "false".to_string(),
            particles: "2".to_string(),
            recommended_mods: vec!["Sodium".into(), "Lithium".into(), "FerriteCore".into()],
        },
        PerformancePresetInfo {
            mode: PerformanceMode::Custom,
            title: "Custom".to_string(),
            summary: "Keeps your manual options.txt and JVM configuration untouched.".to_string(),
            render_distance: 12,
            simulation_distance: 8,
            entity_distance_scaling: "1.0".to_string(),
            max_fps: 120,
            clouds: "true".to_string(),
            particles: "0".to_string(),
            recommended_mods: vec!["Sodium".into(), "Lithium".into(), "FerriteCore".into()],
        },
    ]
}

/// Applies performance preset values to `<game_dir>/options.txt` after creating a `.bak` backup.
pub fn apply_options_preset(game_dir: &Path, mode: PerformanceMode) -> Result<usize> {
    if mode == PerformanceMode::Custom {
        return Ok(0);
    }
    let preset = build_performance_presets()
        .into_iter()
        .find(|p| p.mode == mode)
        .unwrap();

    fs::create_dir_all(game_dir)?;
    let options_path = game_dir.join("options.txt");
    let backup_path = game_dir.join("options.txt.hg-backup");

    let mut map = BTreeMap::<String, String>::new();
    if options_path.is_file() {
        fs::copy(&options_path, &backup_path)?;
        let raw = fs::read_to_string(&options_path)?;
        for line in raw.lines() {
            if let Some((k, v)) = line.split_once(':') {
                map.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
    }

    map.insert("renderDistance".into(), preset.render_distance.to_string());
    map.insert(
        "simulationDistance".into(),
        preset.simulation_distance.to_string(),
    );
    map.insert(
        "entityDistanceScaling".into(),
        preset.entity_distance_scaling,
    );
    map.insert("maxFps".into(), preset.max_fps.to_string());
    map.insert("renderClouds".into(), format!("\"{}\"", preset.clouds));
    map.insert("particles".into(), preset.particles);

    let out: String = map
        .iter()
        .map(|(k, v)| format!("{k}:{v}"))
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&options_path, out + "\n")?;
    Ok(6)
}

pub fn undo_options_preset(game_dir: &Path) -> Result<bool> {
    let options_path = game_dir.join("options.txt");
    let backup_path = game_dir.join("options.txt.hg-backup");
    if !backup_path.is_file() {
        return Ok(false);
    }
    fs::copy(&backup_path, &options_path)?;
    Ok(true)
}

pub use hg_hardware::{HeavyProcessInfo, LiveTelemetrySample};

fn shared_sampler() -> &'static std::sync::Mutex<hg_hardware::TelemetrySampler> {
    static SAMPLER: std::sync::OnceLock<std::sync::Mutex<hg_hardware::TelemetrySampler>> =
        std::sync::OnceLock::new();
    SAMPLER.get_or_init(|| std::sync::Mutex::new(hg_hardware::TelemetrySampler::new()))
}

pub fn list_heavy_background_processes() -> Vec<HeavyProcessInfo> {
    let mut guard = shared_sampler().lock().unwrap_or_else(|e| e.into_inner());
    guard.sample(true).heavy_processes
}

pub fn sample_live_telemetry() -> LiveTelemetrySample {
    let mut guard = shared_sampler().lock().unwrap_or_else(|e| e.into_inner());
    guard.sample(true)
}

#[cfg(windows)]
pub fn set_windows_gpu_preference(java_path: &str, high_performance: bool) -> Result<()> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu.create_subkey("Software\\Microsoft\\DirectX\\UserGpuPreferences")?;
    let val = if high_performance {
        "GpuPreference=2;"
    } else {
        "GpuPreference=1;"
    };
    key.set_value(java_path, &val)?;
    Ok(())
}

#[cfg(not(windows))]
pub fn set_windows_gpu_preference(_java_path: &str, _high_performance: bool) -> Result<()> {
    Ok(())
}

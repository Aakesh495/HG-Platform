use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountType {
    Microsoft,
    Offline,
}

impl AccountType {
    pub fn as_str(&self) -> &'static str {
        match self {
            AccountType::Microsoft => "microsoft",
            AccountType::Offline => "offline",
        }
    }
    pub fn from_str(s: &str) -> Self {
        if s.eq_ignore_ascii_case("microsoft") {
            AccountType::Microsoft
        } else {
            AccountType::Offline
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PerformanceMode {
    MaxFps,
    Balanced,
    VisualQuality,
    IgpuMode,
    Custom,
}

impl PerformanceMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            PerformanceMode::MaxFps => "max_fps",
            PerformanceMode::Balanced => "balanced",
            PerformanceMode::VisualQuality => "visual_quality",
            PerformanceMode::IgpuMode => "igpu_mode",
            PerformanceMode::Custom => "custom",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s {
            "max_fps" => PerformanceMode::MaxFps,
            "visual_quality" => PerformanceMode::VisualQuality,
            "igpu_mode" => PerformanceMode::IgpuMode,
            "custom" => PerformanceMode::Custom,
            _ => PerformanceMode::Balanced,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            PerformanceMode::MaxFps => "Maximum FPS",
            PerformanceMode::Balanced => "Balanced Performance",
            PerformanceMode::VisualQuality => "Visual Quality",
            PerformanceMode::IgpuMode => "Integrated GPU Mode",
            PerformanceMode::Custom => "Custom",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GcType {
    G1GC,
    ZGC,
    Shenandoah,
    ParallelGC,
}

impl GcType {
    pub fn as_str(&self) -> &'static str {
        match self {
            GcType::G1GC => "G1GC",
            GcType::ZGC => "ZGC",
            GcType::Shenandoah => "Shenandoah",
            GcType::ParallelGC => "ParallelGC",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s {
            "ZGC" => GcType::ZGC,
            "Shenandoah" => GcType::Shenandoah,
            "ParallelGC" => GcType::ParallelGC,
            _ => GcType::G1GC,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JvmPresetId {
    HgG1gc,
    Aikar,
    ZgcGen,
    Custom,
}

impl JvmPresetId {
    pub fn as_str(&self) -> &'static str {
        match self {
            JvmPresetId::HgG1gc => "hg_g1gc",
            JvmPresetId::Aikar => "aikar",
            JvmPresetId::ZgcGen => "zgc_gen",
            JvmPresetId::Custom => "custom",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s {
            "aikar" => JvmPresetId::Aikar,
            "zgc_gen" => JvmPresetId::ZgcGen,
            "custom" => JvmPresetId::Custom,
            _ => JvmPresetId::HgG1gc,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LoaderType {
    Vanilla,
    Fabric,
    Quilt,
    Forge,
    Neoforge,
}

impl LoaderType {
    pub fn as_str(&self) -> &'static str {
        match self {
            LoaderType::Vanilla => "vanilla",
            LoaderType::Fabric => "fabric",
            LoaderType::Quilt => "quilt",
            LoaderType::Forge => "forge",
            LoaderType::Neoforge => "neoforge",
        }
    }
    pub fn from_str(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "fabric" => LoaderType::Fabric,
            "quilt" => LoaderType::Quilt,
            "forge" => LoaderType::Forge,
            "neoforge" => LoaderType::Neoforge,
            _ => LoaderType::Vanilla,
        }
    }
    pub fn supports_mods(&self) -> bool {
        !matches!(self, LoaderType::Vanilla)
    }
    pub fn label(&self) -> &'static str {
        match self {
            LoaderType::Vanilla => "Vanilla",
            LoaderType::Fabric => "Fabric",
            LoaderType::Quilt => "Quilt",
            LoaderType::Forge => "Forge",
            LoaderType::Neoforge => "NeoForge",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreset {
    ElectricNavy,
    EmeraldObsidian,
    CyanHorizon,
    AmethystNight,
    CrimsonForge,
}

impl Default for ThemePreset {
    fn default() -> Self {
        ThemePreset::ElectricNavy
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowsOptimizationState {
    pub process_priority: String, // "Normal" | "AboveNormal" | "High"
    pub power_plan_switch_enabled: bool,
    pub gpu_preference_configured: bool,
    pub game_mode_guidance: String,
}

impl Default for WindowsOptimizationState {
    fn default() -> Self {
        Self {
            process_priority: "Normal".to_string(),
            power_plan_switch_enabled: false,
            gpu_preference_configured: false,
            game_mode_guidance: "Windows 11 Game Mode is recommended ON in Windows Settings -> Gaming -> Game Mode (requires no registry changes).".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherSettings {
    pub schema_version: u32,
    pub launcher_data_dir: String,
    pub default_java_path: String,
    pub default_memory_mb: u32,
    pub minimize_on_launch: bool,
    pub eco_mode_on_game_run: bool,
    pub close_behavior: String, // "exit" | "tray"
    pub concurrent_downloads: u32,
    pub ms_client_id: String,
    pub curse_forge_api_key: String,
    pub auto_check_updates: bool,
    #[serde(default)]
    pub last_update_check_at: Option<i64>,
    pub show_snapshots: bool,
    pub theme_preset: ThemePreset,
    pub custom_background_css: String,
    pub theme_accent: String,
    pub windows_opt: WindowsOptimizationState,
    #[serde(default)]
    pub sidebar_collapsed: bool,
    #[serde(default)]
    pub reduced_motion: bool,
    #[serde(default)]
    pub onboarding_dismissed: bool,
    #[serde(default)]
    pub launch_on_startup: bool,
    #[serde(default = "default_network_timeout")]
    pub network_timeout_secs: u32,
    #[serde(default)]
    pub proxy_url: String,
}

fn default_network_timeout() -> u32 {
    60
}

impl LauncherSettings {
    pub fn default_with_data_dir(data_dir: &str, total_ram_mb: u64) -> Self {
        Self {
            schema_version: 3,
            launcher_data_dir: data_dir.to_string(),
            default_java_path: String::new(),
            default_memory_mb: if total_ram_mb >= 15000 { 4096 } else { 3072 },
            minimize_on_launch: true,
            eco_mode_on_game_run: true,
            close_behavior: "exit".to_string(),
            concurrent_downloads: 8,
            ms_client_id: std::env::var("HG_MS_CLIENT_ID").unwrap_or_default(),
            curse_forge_api_key: String::new(),
            auto_check_updates: true,
            last_update_check_at: None,
            show_snapshots: false,
            theme_preset: ThemePreset::ElectricNavy,
            custom_background_css: String::new(),
            theme_accent: "#2685FF".to_string(),
            windows_opt: WindowsOptimizationState::default(),
            sidebar_collapsed: false,
            reduced_motion: false,
            onboarding_dismissed: false,
            launch_on_startup: false,
            network_timeout_secs: 60,
            proxy_url: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountProfile {
    pub id: String,
    #[serde(rename = "type")]
    pub account_type: AccountType,
    pub username: String,
    pub uuid: String,
    pub is_active: bool,
    pub has_valid_token: bool,
    pub token_expires_at: Option<i64>,
    pub owns_minecraft: Option<bool>,
    pub skin_url: Option<String>,
    pub preferred_java_path: Option<String>,
    pub preferred_memory_mb: Option<u32>,
    pub preferred_width: Option<u32>,
    pub preferred_height: Option<u32>,
    pub encrypted_token_blob: Option<String>,
    pub created_at: i64,
    pub last_used_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Installation {
    pub id: String,
    pub name: String,
    pub version_id: String,
    pub base_version: String,
    pub loader_type: LoaderType,
    pub loader_version: Option<String>,
    pub game_dir: String,
    pub java_path: Option<String>,
    pub memory_mb: u32,
    pub gc_type: GcType,
    pub jvm_preset: Option<JvmPresetId>,
    pub jvm_args: String,
    pub resolution_width: u32,
    pub resolution_height: u32,
    pub performance_mode: PerformanceMode,
    pub icon: String,
    pub last_played_at: Option<i64>,
    pub created_at: i64,
    pub is_installed: bool,
    pub integrity_status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerEntry {
    pub id: String,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub is_favorite: bool,
    pub offline_permitted: bool,
    pub notes: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkRun {
    pub id: String,
    pub label: String,
    pub installation_id: String,
    pub mc_version: String,
    pub performance_mode: PerformanceMode,
    pub world_name: String,
    pub render_distance: u32,
    pub simulation_distance: u32,
    pub graphics_quality: String,
    pub duration_sec: u32,
    pub avg_fps: f64,
    pub one_percent_low_fps: f64,
    pub avg_frame_time_ms: f64,
    pub peak_ram_mb: f64,
    pub mod_count: u32,
    pub frame_time_samples_ms: Vec<f64>,
    pub notes: String,
    pub source: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FiveStageBenchmarkEntry {
    pub id: String,
    pub stage: String,
    pub stage_label: String,
    pub installation_id: String,
    pub mc_version: String,
    pub loader_type: LoaderType,
    pub world_name: String,
    pub measurement_kind: String,
    pub payload_json: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupEntry {
    pub id: String,
    pub kind: String,
    pub target_id: String,
    pub target_name: String,
    pub backup_path: String,
    pub size_bytes: u64,
    pub created_at: i64,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LauncherNotification {
    pub id: String,
    pub timestamp: i64,
    pub notif_type: String,
    pub title: String,
    pub message: String,
    pub is_read: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinEntry {
    pub id: String,
    pub name: String,
    pub model: String,  // "classic" | "slim"
    pub format: String, // "64x64" | "64x32"
    pub file_path: String,
    pub sha256: String,
    pub source: String, // "imported" | "downloaded" | "builtin"
    pub source_url: Option<String>,
    pub legacy_converted: bool,
    pub category: String,
    pub creator: Option<String>,
    pub remote_id: Option<String>,
    pub remote_provider: Option<String>,
    pub file_size: u64,
    pub is_favorite: bool,
    pub last_used_at: Option<i64>,
    pub deleted_at: Option<i64>,
    pub thumb_path: Option<String>,
    pub is_active: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinSearchHistoryEntry {
    pub id: String,
    pub query: String,
    pub category: String,
    pub sort_by: String,
    pub created_at: i64,
}

pub use hg_network::DownloadProgress;

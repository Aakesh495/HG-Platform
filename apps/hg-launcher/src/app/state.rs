use crate::app::configuration::ConfigFileEntry;
use crate::core::{
    detect_hardware_specs, detect_hardware_specs_fast, HardwareSpecs, HeavyProcessInfo,
};
use crate::database::models::{
    AccountProfile, BenchmarkRun, DownloadProgress, Installation, LauncherNotification,
    LauncherSettings, ServerEntry, SkinEntry,
};
use crate::database::LauncherDatabase;
use crate::minecraft::{
    detect_java_runtimes, JavaRuntime, MojangVersionEntry, ServerStatusResult, WorldInfo,
};
use crate::mod_manager::{
    scan_compatibility_from_mods, CompatibilityReport, CurseForgeHit, InstalledModItem,
    ModrinthHit, ModrinthProjectDetails,
};
use crate::network::build_http_client;
use crate::security::SecretProtector;
use crate::services::{DeviceCodePrompt, DoctorDiagnosis};
use crate::skin_manager::{
    ensure_default_skin, OnlineSkinResult, Skin3DPreviewState, SkinSearchSort, DEFAULT_SKIN_ID,
};
use crate::utils::MemoryLogStore;
use anyhow::Result;
use hg_logging::unix_millis_now;
use reqwest::Client;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavTab {
    Home,
    Installations,
    Versions,
    Skins,
    ModrinthStore,
    ResourcePacks,
    ShaderPacks,
    Performance,
    Compatibility,
    Runtimes,
    Downloads,
    Settings,
    Accounts,
}

impl NavTab {
    pub fn label(&self) -> &'static str {
        match self {
            NavTab::Home => "Dashboard",
            NavTab::Installations => "Game Library",
            NavTab::Versions => "Versions",
            NavTab::Skins => "Skin Studio",
            NavTab::ModrinthStore => "Mod Marketplace",
            NavTab::ResourcePacks => "Resource Packs",
            NavTab::ShaderPacks => "Shader Packs",
            NavTab::Performance => "Performance Center",
            NavTab::Compatibility => "Compatibility Manager",
            NavTab::Runtimes => "Runtimes",
            NavTab::Downloads => "Downloads",
            NavTab::Settings => "Settings",
            NavTab::Accounts => "Accounts",
        }
    }

    pub fn subtitle(&self) -> &'static str {
        match self {
            NavTab::Home => "Overview, quick launch, and live system telemetry",
            NavTab::Installations => {
                "Manage Minecraft profiles, saved worlds, multiplayer servers, and Windows games"
            }
            NavTab::Versions => "Browse Mojang releases and configure mod loaders",
            NavTab::Skins => "Interactive 3D character preview, uploads, and online search",
            NavTab::ModrinthStore => "Search and install Modrinth & CurseForge mods and modpacks",
            NavTab::ResourcePacks => "Manage installed resource packs and browse Modrinth",
            NavTab::ShaderPacks => "Manage installed shader packs and browse Modrinth",
            NavTab::Performance => "Hardware diagnostics, FPS presets, and JVM optimization",
            NavTab::Compatibility => "Mod compatibility scanner, security audit, and Game Doctor",
            NavTab::Runtimes => "Manage isolated Minecraft Java Runtime and HG Native Runtime",
            NavTab::Downloads => "Active transfers, completed tasks, and retry queue",
            NavTab::Settings => "Configure appearance, Java, memory, network, and accounts",
            NavTab::Accounts => "Microsoft OAuth 2.0 and local offline player profiles",
        }
    }
}

#[derive(Debug, Clone)]
pub struct DownloadHistoryItem {
    pub id: String,
    pub label: String,
    pub kind: String,
    pub status: String, // "completed" | "failed" | "cancelled"
    pub size_bytes: u64,
    pub details: String,
    pub timestamp: i64,
    pub retry_installation_id: Option<String>,
}

#[derive(Debug, Clone)]
pub enum ConfirmAction {
    DeleteInstallation {
        id: String,
        name: String,
    },
    DeleteAccount {
        id: String,
        username: String,
    },
    DeleteSkin {
        id: String,
        name: String,
    },
    DeleteServer {
        id: String,
        name: String,
    },
    UninstallContent {
        path: String,
        name: String,
    },
    DeleteBackup {
        id: String,
        name: String,
        backup_path: String,
    },
}

pub enum AppEvent {
    Toast(String, bool),
    DownloadProgress(DownloadProgress),
    DownloadRecorded(DownloadHistoryItem),
    ManifestLoaded(Vec<MojangVersionEntry>),
    ManifestError(String),
    ModrinthResults {
        project_type: String,
        hits: Vec<ModrinthHit>,
        total_hits: usize,
    },
    ModrinthSearchError {
        project_type: String,
        error: String,
    },
    ModrinthDetailsLoaded(ModrinthProjectDetails),
    ModIconLoaded(String, Vec<u8>),
    CurseForgeResults(Vec<CurseForgeHit>),
    OnlineSkinResults(Vec<OnlineSkinResult>),
    OnlineSkinError(String),
    OfflineSkinInstallDone(Result<Vec<String>, String>),
    ServerPinged(ServerStatusResult),
    MsDeviceCodePrompt(DeviceCodePrompt),
    MsLoginSuccess(AccountProfile),
    InstallFinished {
        inst_id: String,
        ok: bool,
        message: String,
    },
    ModInstallFinished {
        key: String,
        ok: bool,
        message: String,
    },
    RefreshAll,
    JavaRuntimesDetected(Vec<JavaRuntime>),
    HardwareSpecsRefined(HardwareSpecs),
    InstallationContextReady {
        inst_id: String,
        worlds: Vec<WorldInfo>,
        mods: Vec<InstalledModItem>,
        resourcepacks: Vec<InstalledModItem>,
        shaders: Vec<InstalledModItem>,
        compat_report: Option<CompatibilityReport>,
        doctor_findings: Vec<DoctorDiagnosis>,
        config_files: Vec<ConfigFileEntry>,
    },
    SystemTelemetrySample {
        cpu_percent: f32,
        ram_used_mb: u64,
        ram_total_mb: u64,
        available_ram_mb: u64,
        heavy_processes: Vec<HeavyProcessInfo>,
    },
    GameStarted {
        pid: u32,
        prep_ms: f64,
        inst_name: String,
        username: String,
    },
    LaunchStage {
        stage: String,
        progress: f32,
        log_line: Option<String>,
    },
    GameLaunchFailed(String),
    GameMilestone {
        kind: String,
        elapsed_ms: f64,
    },
    GameLogLine(String),
    GameExited {
        code: Option<i32>,
        summary: Option<String>,
    },
    RuntimesUpdated(Vec<hg_runtime_api::RuntimeSnapshot>),
    RuntimeLogsLoaded {
        runtime_id: String,
        entries: Vec<crate::utils::LogEntry>,
    },
    RuntimeActionDone {
        message: String,
        is_error: bool,
    },
    NativeDiagnosticsUpdated {
        snapshot: Option<hg_native_client::NativeEngineDiagnosticsDto>,
        error: Option<String>,
    },
    GamesUpdated(Vec<hg_platform_core::GameEntryDto>),
    GamesScanDone {
        added: usize,
        error: Option<String>,
    },
    SteamScanDone {
        found: Vec<hg_platform_core::GameEntryDto>,
        error: Option<String>,
    },
    ModDepsScanDone {
        inst_id: String,
        result: crate::mod_manager::LocalDependencyScanResult,
    },
    ModProfilePreviewDone {
        inst_id: String,
        profile: crate::mod_manager::ModProfile,
        entries: Vec<crate::mod_manager::ModProfileEntry>,
        preview: crate::mod_manager::LocalDependencyScanResult,
    },
    ModProfileSwitchDone {
        inst_id: String,
        profile_name: String,
        changed: usize,
        backup_entry: Option<crate::database::models::BackupEntry>,
        error: Option<String>,
    },
    ModUpdatesChecked {
        inst_id: String,
        result: Option<crate::mod_manager::ModUpdateCheckResult>,
        error: Option<String>,
    },
    CpuFreqMeasured(Option<u64>),
    ModpackOpDone {
        message: String,
        is_error: bool,
        refresh: bool,
    },
    WorldOpDone {
        message: String,
        is_error: bool,
        refresh: bool,
    },
    UpdateCheckFinished {
        checked_at_ms: Option<i64>,
        state: hg_platform_core::UpdateCheckState,
    },
}

pub const EVENT_CHANNEL_CAPACITY: usize = 512;

/// Bounded event channel wrapper preventing unbounded memory growth while tracking saturation.
/// Uses `try_send` so workers and shutdown paths can never deadlock if the UI stops draining.
#[derive(Clone)]
pub struct BoundedEventSender {
    inner: mpsc::Sender<AppEvent>,
    dropped_count: Arc<AtomicU64>,
    saturation_events: Arc<AtomicU64>,
}

impl BoundedEventSender {
    pub fn new(capacity: usize) -> (Self, mpsc::Receiver<AppEvent>) {
        let (inner, rx) = mpsc::channel(capacity.max(16));
        (
            Self {
                inner,
                dropped_count: Arc::new(AtomicU64::new(0)),
                saturation_events: Arc::new(AtomicU64::new(0)),
            },
            rx,
        )
    }

    pub fn send(&self, event: AppEvent) -> Result<(), &'static str> {
        match self.inner.try_send(event) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => {
                self.saturation_events.fetch_add(1, Ordering::Relaxed);
                self.dropped_count.fetch_add(1, Ordering::Relaxed);
                tracing::warn!(
                    "Event channel full (capacity {EVENT_CHANNEL_CAPACITY}); dropped event"
                );
                Err("event channel full")
            }
            Err(mpsc::error::TrySendError::Closed(_)) => Err("event channel closed"),
        }
    }

    pub fn dropped_count(&self) -> u64 {
        self.dropped_count.load(Ordering::Relaxed)
    }

    pub fn saturation_events(&self) -> u64 {
        self.saturation_events.load(Ordering::Relaxed)
    }
}

struct TelemetryWorkerControl {
    signal: Mutex<(bool, bool)>, // (sample_requested, shutdown)
    cv: Condvar,
}

pub struct AppState {
    pub data_dir: PathBuf,
    pub db: LauncherDatabase,
    pub protector: SecretProtector,
    pub http: Client,
    pub runtime: Arc<Runtime>,
    pub tx: BoundedEventSender,
    pub rx: mpsc::Receiver<AppEvent>,
    telemetry_ctrl: Arc<TelemetryWorkerControl>,
    telemetry_thread: Option<std::thread::JoinHandle<()>>,

    pub active_tab: NavTab,
    pub settings: LauncherSettings,
    pub accounts: Vec<AccountProfile>,
    pub installations: Vec<Installation>,
    pub selected_inst_id: String,
    pub java_runtimes: Vec<JavaRuntime>,
    pub hardware: HardwareSpecs,
    pub servers: Vec<ServerEntry>,
    pub server_statuses: HashMap<String, ServerStatusResult>,
    pub worlds: Vec<WorldInfo>,
    pub installed_mods: Vec<InstalledModItem>,
    pub installed_resourcepacks: Vec<InstalledModItem>,
    pub installed_shaders: Vec<InstalledModItem>,
    pub compat_report: Option<CompatibilityReport>,
    pub doctor_findings: Vec<DoctorDiagnosis>,
    pub skins: Vec<SkinEntry>,
    pub skin_3d: Skin3DPreviewState,
    pub benchmarks: Vec<BenchmarkRun>,
    pub notifications: Vec<LauncherNotification>,
    pub logs: MemoryLogStore,

    pub manifest: Vec<MojangVersionEntry>,
    pub manifest_loading: bool,
    pub manifest_error: Option<String>,
    pub modrinth_hits: Vec<ModrinthHit>,
    pub rp_hits: Vec<ModrinthHit>,
    pub sh_hits: Vec<ModrinthHit>,
    pub curseforge_hits: Vec<CurseForgeHit>,
    pub online_skin_hits: Vec<OnlineSkinResult>,
    pub device_code_prompt: Option<DeviceCodePrompt>,
    pub download_progress: Option<DownloadProgress>,
    pub download_cancel: Option<Arc<AtomicBool>>,
    pub download_history: Vec<DownloadHistoryItem>,
    pub game_running: bool,
    pub launch_in_progress: bool,
    pub game_window_ready: bool,
    pub game_pid: Option<u32>,
    pub game_launch_started_at: Option<Instant>,
    pub last_launch_prep_ms: Option<f64>,
    pub last_launch_first_output_ms: Option<f64>,
    pub last_launch_to_window_ms: Option<f64>,
    pub last_launch_to_menu_ms: Option<f64>,
    pub launch_stage: String,
    pub launch_progress: f32,
    pub launch_last_log_line: String,
    pub last_launch_status: String,
    pub last_launch_failure: Option<String>,
    pub game_recent_logs: VecDeque<String>,
    pub toast: Option<(String, bool, Instant)>,

    // Startup & Performance Telemetry
    pub process_started_at: Instant,
    pub startup_init_ms: Option<f64>,
    pub window_visible_ms: Option<f64>,
    pub dashboard_ready_ms: Option<f64>,
    pub startup_context_ready: bool,
    pub java_scan_complete: bool,
    pub live_cpu_percent: f32,
    pub live_ram_used_mb: u64,
    pub live_ram_total_mb: u64,
    pub telemetry_history: hg_hardware::TelemetryHistory,
    pub heavy_processes: Vec<HeavyProcessInfo>,
    pub heavy_processes_loading: bool,
    pub last_telemetry_sample: Option<Instant>,

    // Shell & UX state
    pub sidebar_width_anim: f32,
    pub show_notifications: bool,
    pub show_account_menu: bool,
    pub confirm_action: Option<ConfirmAction>,
    pub splash_until: Instant,
    pub hero_banner_tex: Option<egui::TextureHandle>,
    pub avatar_tex_cache: Option<(String, egui::TextureHandle)>,
    pub installing_keys: HashSet<String>,

    // Game Library & Versions form state
    pub library_subtab: usize,
    pub library_search: String,
    pub library_loader_filter: usize,
    pub library_sort: usize,
    pub new_inst_name: String,
    pub new_inst_version: String,
    pub new_inst_loader: usize,
    pub versions_search: String,
    pub versions_show_all: bool,
    pub new_offline_user: String,

    // Marketplace & Packs state
    pub mod_search_query: String,
    pub mod_search_type: usize, // 0=mod, 1=resourcepack, 2=shader, 3=modpack
    pub mod_provider: usize,    // 0=Modrinth, 1=CurseForge
    pub mod_loader_filter: usize,
    pub mod_sort_by: usize,
    pub mod_mc_filter: String,
    pub mod_category_filter: String,
    pub mod_offset: usize,
    pub mod_loading: bool,
    pub mod_error: Option<String>,
    pub mod_total_hits: usize,
    pub mod_has_searched: bool,
    pub mod_search_dirty: bool,
    pub mod_debounce_at: Option<Instant>,
    pub selected_mod_details: Option<ModrinthProjectDetails>,
    pub mod_icon_cache: HashMap<String, egui::TextureHandle>,
    pub mod_icon_images: HashMap<String, egui::ColorImage>,
    pub mod_icon_requested: HashSet<String>,

    // Resource Packs & Shaders dedicated browse state
    pub rp_search_query: String,
    pub rp_loading: bool,
    pub rp_error: Option<String>,
    pub rp_total_hits: usize,
    pub rp_has_searched: bool,
    pub sh_search_query: String,
    pub sh_loading: bool,
    pub sh_error: Option<String>,
    pub sh_total_hits: usize,
    pub sh_has_searched: bool,

    // Skin Studio
    pub skin_search_query: String,
    pub skin_search_sort: SkinSearchSort,
    pub skin_search_page: u32,
    pub selected_online_skin: Option<OnlineSkinResult>,
    pub default_skin_id: String,
    pub skin_import_url: String,
    pub skins_loading: bool,
    pub skins_error: Option<String>,
    pub offline_skin_installing: bool,
    pub offline_skin_error: Option<String>,
    pub skin_thumb_cache: HashMap<String, egui::TextureHandle>,
    pub preview_override: Option<(String, String, Vec<u8>)>,

    // Multiplayer & Compatibility & Settings
    pub new_server_name: String,
    pub new_server_addr: String,
    pub new_server_port: String,
    pub compat_subtab: usize,
    pub config_files: Vec<crate::app::configuration::ConfigFileEntry>,
    pub selected_config_path: String,
    pub selected_config_text: String,
    pub settings_category: usize,
    pub total_playtime_secs: u64,

    // HG Platform Runtime Management
    pub platform_config: hg_platform_core::PlatformConfig,
    pub runtime_manager: hg_runtime_manager::RuntimeManager,
    pub java_runtime_adapter: Arc<hg_runtime_java::JavaRuntimeAdapter>,
    pub native_runtime_adapter: Arc<hg_native_client::NativeRuntimeAdapter>,
    pub runtime_snapshots: Vec<hg_runtime_api::RuntimeSnapshot>,
    pub runtime_logs: Vec<crate::utils::LogEntry>,
    pub selected_runtime_id: String,
    pub runtime_busy: bool,
    pub native_diagnostics: Option<hg_native_client::NativeEngineDiagnosticsDto>,
    pub native_diagnostics_error: Option<String>,
    pub native_diagnostics_loading: bool,

    // Unified Windows Game Library (Phase 4.2) & Phase 5 caches/UI state
    pub games: Vec<hg_platform_core::GameEntryDto>,
    pub games_scanning: bool,
    pub games_error: Option<String>,
    pub steam_discovered_games: Vec<hg_platform_core::GameEntryDto>,
    pub steam_scanning: bool,
    pub steam_scan_error: Option<String>,
    pub game_profiles_cache: HashMap<String, Vec<hg_platform_core::GameProfileDto>>,
    pub editing_game_profile: Option<hg_platform_core::GameProfileDto>,

    pub mod_profiles_cache: Vec<crate::mod_manager::ModProfile>,
    pub new_mod_profile_name: String,
    pub renaming_mod_profile: Option<(String, String)>,
    pub backup_before_profile_switch: bool,
    pub mod_profile_switching: bool,
    pub pending_mod_profile_switch: Option<(
        crate::mod_manager::ModProfile,
        Vec<crate::mod_manager::ModProfileEntry>,
        crate::mod_manager::LocalDependencyScanResult,
    )>,
    pub backup_entries_cache: Vec<crate::database::models::BackupEntry>,
    pub mod_dep_scan: Option<crate::mod_manager::LocalDependencyScanResult>,
    pub mod_dep_scanning: bool,
    pub mod_update_result: Option<crate::mod_manager::ModUpdateCheckResult>,
    pub mod_update_checking: bool,
    pub mod_update_error: Option<String>,

    pub perf_sessions_cache: Vec<hg_platform_core::PerfSessionDto>,
    pub perf_session_notes_input: String,
    pub editing_perf_session: Option<(String, String)>,
    pub cpu_freq_mhz: Option<u64>,
    pub cpu_freq_checked: bool,
    pub cpu_freq_loading: bool,

    pub update_feed_url: String,
    pub update_checking: bool,
    pub update_check_state: Option<hg_platform_core::UpdateCheckState>,

    // Phase 6 background operation guards (prevent duplicate submissions)
    pub modpack_busy: bool,
    pub world_op_busy: bool,
}

impl AppState {
    pub fn initialize() -> Result<Self> {
        Self::initialize_with_start(Instant::now())
    }

    pub fn initialize_with_start(started_at: Instant) -> Result<Self> {
        let data_dir = std::env::var("HG_LAUNCHER_DATA_DIR")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::config_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("HG-Launcher")
            });

        let db = LauncherDatabase::open(&data_dir)?;
        let protector = SecretProtector::new(Some(data_dir.clone()));
        let hardware = detect_hardware_specs_fast();
        let defaults = LauncherSettings::default_with_data_dir(
            &data_dir.to_string_lossy(),
            hardware.total_ram_mb,
        );

        let mut settings = db.get_settings(&defaults)?;
        if !settings.curse_forge_api_key.is_empty()
            && SecretProtector::is_encrypted_blob(&settings.curse_forge_api_key)
        {
            if let Ok(plain) = protector.decrypt(&settings.curse_forge_api_key) {
                if !settings.curse_forge_api_key.starts_with("rustdpapi:") {
                    if let Ok(reenc) = protector.encrypt(&plain) {
                        let mut to_save = settings.clone();
                        to_save.curse_forge_api_key = reenc;
                        let _ = db.save_settings(&to_save);
                    }
                }
                settings.curse_forge_api_key = plain;
            } else {
                settings.curse_forge_api_key.clear();
            }
        }

        let mut skins = db.list_skins(false)?;
        let default_png = data_dir
            .join("skins")
            .join("imported")
            .join("default-steve.png");
        if !skins.iter().any(|s| s.id == DEFAULT_SKIN_ID) || !default_png.is_file() {
            ensure_default_skin(&db, &data_dir)?;
            skins = db.list_skins(false)?;
        }

        let accounts = db.list_accounts()?;
        let installations = db.list_installations()?;
        let selected_inst_id = installations
            .first()
            .map(|i| i.id.clone())
            .unwrap_or_default();
        let servers = db.list_servers()?;
        let benchmarks = db.list_benchmarks()?;
        let notifications = db.list_notifications()?;

        let http = build_http_client()?;
        let runtime = Arc::new(Runtime::new()?);
        let (tx, rx) = BoundedEventSender::new(EVENT_CHANNEL_CAPACITY);
        let telemetry_ctrl = Arc::new(TelemetryWorkerControl {
            signal: Mutex::new((false, false)),
            cv: Condvar::new(),
        });
        let telemetry_thread = {
            let ctrl = telemetry_ctrl.clone();
            let tx_tel = tx.clone();
            std::thread::Builder::new()
                .name("hg-telemetry".to_string())
                .spawn(move || loop {
                    let should_sample = {
                        let mut guard = ctrl.signal.lock().unwrap_or_else(|e| e.into_inner());
                        while !guard.0 && !guard.1 {
                            guard = ctrl.cv.wait(guard).unwrap_or_else(|e| e.into_inner());
                        }
                        if guard.1 {
                            return;
                        }
                        guard.0 = false;
                        true
                    };
                    if should_sample {
                        let sample = crate::core::sample_live_telemetry();
                        let _ = tx_tel.send(AppEvent::SystemTelemetrySample {
                            cpu_percent: sample.cpu_percent,
                            ram_used_mb: sample.ram_used_mb,
                            ram_total_mb: sample.ram_total_mb,
                            available_ram_mb: sample.available_ram_mb,
                            heavy_processes: sample.heavy_processes,
                        });
                    }
                })
                .ok()
        };
        let logs = MemoryLogStore::default();
        logs.push(
            "INFO",
            &format!(
                "HG-Launcher Rust Edition v1.1.0 initialized (data_dir={})",
                data_dir.display()
            ),
        );

        let sidebar_w = if settings.sidebar_collapsed {
            68.0
        } else {
            236.0
        };
        let default_skin_id = db
            .get_default_skin_id()
            .unwrap_or_else(|| DEFAULT_SKIN_ID.to_string());
        let init_ms = started_at.elapsed().as_secs_f64() * 1000.0;
        let total_ram_mb = hardware.total_ram_mb;
        let avail_ram_mb = hardware.available_ram_mb;

        let platform_paths = hg_platform_core::PlatformPaths::from_root(data_dir.clone());
        let _ = platform_paths.ensure_platform_dirs();
        let platform_config = hg_platform_core::PlatformConfig::load_or_default(
            &platform_paths.platform_config_path(),
        )
        .unwrap_or_default();
        let runtime_manager =
            hg_runtime_manager::RuntimeManager::new(platform_config.max_log_entries_per_runtime);
        let java_runtime_adapter =
            Arc::new(hg_runtime_java::JavaRuntimeAdapter::new(data_dir.clone()));
        let native_override = platform_config
            .native_runtime_exe
            .as_deref()
            .map(PathBuf::from);
        let native_runtime_adapter =
            Arc::new(hg_native_client::NativeRuntimeAdapter::new(native_override));

        let games = db.list_games().unwrap_or_default();
        let game_profiles_cache = db.list_all_game_profiles().unwrap_or_default();
        let mod_profiles_cache = if selected_inst_id.is_empty() {
            Vec::new()
        } else {
            db.list_mod_profiles(&selected_inst_id).unwrap_or_default()
        };
        let backup_entries_cache = if selected_inst_id.is_empty() {
            Vec::new()
        } else {
            db.list_backup_entries_for_target(&selected_inst_id)
                .unwrap_or_default()
        };
        let perf_sessions_cache = db.list_perf_sessions(200).unwrap_or_default();
        let state = Self {
            data_dir,
            db,
            protector,
            http,
            runtime,
            tx,
            rx,
            telemetry_ctrl,
            telemetry_thread,
            active_tab: NavTab::Home,
            settings,
            accounts,
            installations,
            selected_inst_id,
            java_runtimes: Vec::new(),
            hardware,
            servers,
            server_statuses: HashMap::new(),
            worlds: Vec::new(),
            installed_mods: Vec::new(),
            installed_resourcepacks: Vec::new(),
            installed_shaders: Vec::new(),
            compat_report: None,
            doctor_findings: Vec::new(),
            skins,
            skin_3d: Skin3DPreviewState::default(),
            benchmarks,
            notifications,
            logs,
            manifest: Vec::new(),
            manifest_loading: false,
            manifest_error: None,
            modrinth_hits: Vec::new(),
            rp_hits: Vec::new(),
            sh_hits: Vec::new(),
            curseforge_hits: Vec::new(),
            online_skin_hits: Vec::new(),
            device_code_prompt: None,
            download_progress: None,
            download_cancel: None,
            download_history: Vec::new(),
            game_running: false,
            launch_in_progress: false,
            game_window_ready: false,
            game_pid: None,
            game_launch_started_at: None,
            last_launch_prep_ms: None,
            last_launch_first_output_ms: None,
            last_launch_to_window_ms: None,
            last_launch_to_menu_ms: None,
            launch_stage: String::new(),
            launch_progress: 0.0,
            launch_last_log_line: String::new(),
            last_launch_status: "Idle".to_string(),
            last_launch_failure: None,
            game_recent_logs: VecDeque::with_capacity(200),
            toast: None,
            process_started_at: started_at,
            startup_init_ms: Some(init_ms),
            window_visible_ms: None,
            dashboard_ready_ms: None,
            startup_context_ready: false,
            java_scan_complete: false,
            live_cpu_percent: 0.0,
            live_ram_used_mb: total_ram_mb.saturating_sub(avail_ram_mb),
            live_ram_total_mb: total_ram_mb,
            telemetry_history: hg_hardware::TelemetryHistory::default(),
            heavy_processes: Vec::new(),
            heavy_processes_loading: false,
            last_telemetry_sample: None,
            sidebar_width_anim: sidebar_w,
            show_notifications: false,
            show_account_menu: false,
            confirm_action: None,
            splash_until: Instant::now(),
            hero_banner_tex: None,
            avatar_tex_cache: None,
            installing_keys: HashSet::new(),
            library_subtab: 0,
            library_search: String::new(),
            library_loader_filter: 0,
            library_sort: 0,
            new_inst_name: "Fabric 1.21.1".to_string(),
            new_inst_version: "1.21.1".to_string(),
            new_inst_loader: 1,
            versions_search: String::new(),
            versions_show_all: false,
            new_offline_user: String::new(),
            mod_search_query: String::new(),
            mod_search_type: 0,
            mod_provider: 0,
            mod_loader_filter: 0,
            mod_sort_by: 1,
            mod_mc_filter: String::new(),
            mod_category_filter: String::new(),
            mod_offset: 0,
            mod_loading: false,
            mod_error: None,
            mod_total_hits: 0,
            mod_has_searched: false,
            mod_search_dirty: false,
            mod_debounce_at: None,
            selected_mod_details: None,
            mod_icon_cache: HashMap::new(),
            mod_icon_images: HashMap::new(),
            mod_icon_requested: HashSet::new(),
            rp_search_query: String::new(),
            rp_loading: false,
            rp_error: None,
            rp_total_hits: 0,
            rp_has_searched: false,
            sh_search_query: String::new(),
            sh_loading: false,
            sh_error: None,
            sh_total_hits: 0,
            sh_has_searched: false,
            skin_search_query: String::new(),
            skin_search_sort: SkinSearchSort::Popular,
            skin_search_page: 1,
            selected_online_skin: None,
            default_skin_id,
            skin_import_url: String::new(),
            skins_loading: false,
            skins_error: None,
            offline_skin_installing: false,
            offline_skin_error: None,
            skin_thumb_cache: HashMap::new(),
            preview_override: None,
            new_server_name: String::new(),
            new_server_addr: String::new(),
            new_server_port: "25565".to_string(),
            compat_subtab: 0,
            config_files: Vec::new(),
            selected_config_path: String::new(),
            selected_config_text: String::new(),
            settings_category: 0,
            total_playtime_secs: 0,
            platform_config,
            runtime_manager,
            java_runtime_adapter,
            native_runtime_adapter,
            runtime_snapshots: Vec::new(),
            runtime_logs: Vec::new(),
            selected_runtime_id: "hg-native".to_string(),
            runtime_busy: false,
            native_diagnostics: None,
            native_diagnostics_error: None,
            native_diagnostics_loading: false,
            games,
            games_scanning: false,
            games_error: None,
            steam_discovered_games: Vec::new(),
            steam_scanning: false,
            steam_scan_error: None,
            game_profiles_cache,
            editing_game_profile: None,
            mod_profiles_cache,
            new_mod_profile_name: String::new(),
            renaming_mod_profile: None,
            backup_before_profile_switch: true,
            mod_profile_switching: false,
            pending_mod_profile_switch: None,
            backup_entries_cache,
            mod_dep_scan: None,
            mod_dep_scanning: false,
            mod_update_result: None,
            mod_update_checking: false,
            mod_update_error: None,
            perf_sessions_cache,
            perf_session_notes_input: String::new(),
            editing_perf_session: None,
            cpu_freq_mhz: None,
            cpu_freq_checked: false,
            cpu_freq_loading: false,
            update_feed_url: String::new(),
            update_checking: false,
            update_check_state: None,
            modpack_busy: false,
            world_op_busy: false,
        };
        state.spawn_background_startup();
        Ok(state)
    }

    pub fn spawn_background_startup(&self) {
        let tx = self.tx.clone();
        let data_dir = self.data_dir.clone();
        let db = self.db.clone();
        let inst_opt = self.selected_installation().cloned();
        let initial_skin_count = self.skins.len();

        // 1. Fast async Java runtime scan + installation context scan (runs immediately without blocking window open)
        std::thread::spawn(move || {
            let runtimes = detect_java_runtimes(&data_dir);
            let _ = tx.send(AppEvent::JavaRuntimesDetected(runtimes));

            if let Some(inst) = inst_opt {
                let ctx = collect_installation_context(&inst);
                let _ = tx.send(ctx);
            } else {
                let _ = tx.send(AppEvent::InstallationContextReady {
                    inst_id: String::new(),
                    worlds: Vec::new(),
                    mods: Vec::new(),
                    resourcepacks: Vec::new(),
                    shaders: Vec::new(),
                    compat_report: None,
                    doctor_findings: Vec::new(),
                    config_files: Vec::new(),
                });
            }

            // Pick up any stray PNGs / legacy metadata in skins folder in background
            if ensure_default_skin(&db, &data_dir).is_ok() {
                if let Ok(updated) = db.list_skins(false) {
                    if updated.len() != initial_skin_count {
                        let _ = tx.send(AppEvent::RefreshAll);
                    }
                }
            }
        });

        // 2. Refine full hardware specs (VRAM / storage bus) off the UI thread
        let tx_hw = self.tx.clone();
        std::thread::spawn(move || {
            let hw = detect_hardware_specs();
            let _ = tx_hw.send(AppEvent::HardwareSpecsRefined(hw));
        });

        // 3. Register and discover HG Platform runtimes asynchronously
        let mgr = self.runtime_manager.clone();
        let java_adapter = self.java_runtime_adapter.clone();
        let native_adapter = self.native_runtime_adapter.clone();
        let tx_rt = self.tx.clone();
        self.runtime.spawn(async move {
            mgr.register(java_adapter).await;
            mgr.register(native_adapter).await;
            let snaps = mgr.discover_all().await;
            let _ = tx_rt.send(AppEvent::RuntimesUpdated(snaps));
        });
    }

    pub fn request_telemetry_sample(&mut self, force: bool) {
        if self.heavy_processes_loading {
            return;
        }
        if !force {
            if let Some(last) = self.last_telemetry_sample {
                if last.elapsed() < Duration::from_millis(2500) {
                    return;
                }
            }
        }
        self.heavy_processes_loading = true;
        let mut guard = self
            .telemetry_ctrl
            .signal
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.0 = true;
        self.telemetry_ctrl.cv.notify_one();
    }

    pub fn rescan_java_async(&self) {
        let tx = self.tx.clone();
        let data_dir = self.data_dir.clone();
        std::thread::spawn(move || {
            let runtimes = detect_java_runtimes(&data_dir);
            let _ = tx.send(AppEvent::JavaRuntimesDetected(runtimes));
        });
    }

    pub fn selected_installation(&self) -> Option<&Installation> {
        self.installations
            .iter()
            .find(|i| i.id == self.selected_inst_id)
            .or_else(|| self.installations.first())
    }

    pub fn active_account(&self) -> Option<&AccountProfile> {
        self.accounts
            .iter()
            .find(|a| a.is_active)
            .or_else(|| self.accounts.first())
    }

    pub fn active_skin(&self) -> Option<&SkinEntry> {
        self.skins
            .iter()
            .find(|s| s.is_active)
            .or_else(|| self.skins.first())
    }

    pub fn sync_active_skin_to_instance(&mut self) {
        if let (Some(inst), Some(acc), Some(skin)) = (
            self.selected_installation().cloned(),
            self.active_account().cloned(),
            self.active_skin().cloned(),
        ) {
            if let Err(e) = crate::skin_manager::apply_offline_skin_to_instance(&inst, &acc, &skin)
            {
                self.offline_skin_error = Some(e.to_string());
            } else {
                self.offline_skin_error = None;
            }
        }
    }

    pub fn notify(&mut self, msg: impl Into<String>, is_error: bool) {
        let m = msg.into();
        self.logs.push(if is_error { "ERROR" } else { "INFO" }, &m);
        self.toast = Some((m, is_error, Instant::now()));
    }

    pub fn push_persistent_notif(&mut self, title: &str, message: &str, notif_type: &str) {
        let n = LauncherNotification {
            id: Uuid::new_v4().to_string(),
            timestamp: unix_millis_now(),
            notif_type: notif_type.to_string(),
            title: title.to_string(),
            message: message.to_string(),
            is_read: false,
        };
        let _ = self.db.push_notification(&n);
        if let Ok(list) = self.db.list_notifications() {
            self.notifications = list;
        }
    }

    pub fn save_current_settings(&mut self) -> Result<()> {
        let mut to_save = self.settings.clone();
        if !to_save.curse_forge_api_key.trim().is_empty() {
            if let Ok(enc) = self.protector.encrypt(to_save.curse_forge_api_key.trim()) {
                to_save.curse_forge_api_key = enc;
            }
        }
        self.db.save_settings(&to_save)
    }

    pub fn refresh_all_db(&mut self) {
        if let Ok(a) = self.db.list_accounts() {
            self.accounts = a;
        }
        if let Ok(i) = self.db.list_installations() {
            self.installations = i;
            if !self
                .installations
                .iter()
                .any(|x| x.id == self.selected_inst_id)
            {
                self.selected_inst_id = self
                    .installations
                    .first()
                    .map(|x| x.id.clone())
                    .unwrap_or_default();
            }
        }
        if let Ok(s) = self.db.list_servers() {
            self.servers = s;
        }
        if let Ok(sk) = self.db.list_skins(false) {
            self.skins = sk;
            self.avatar_tex_cache = None;
        }
        if let Ok(b) = self.db.list_benchmarks() {
            self.benchmarks = b;
        }
        if let Ok(n) = self.db.list_notifications() {
            self.notifications = n;
        }
        if let Ok(g) = self.db.list_games() {
            self.games = g;
        }
        self.refresh_game_profiles();
        self.refresh_mod_profiles();
        self.refresh_backup_entries();
        self.refresh_perf_sessions();
        if self.java_runtimes.is_empty() {
            self.rescan_java_async();
        }
        self.refresh_selected_installation_context_async();
    }

    pub fn refresh_game_profiles(&mut self) {
        if let Ok(map) = self.db.list_all_game_profiles() {
            self.game_profiles_cache = map;
        }
    }

    pub fn refresh_mod_profiles(&mut self) {
        if self.selected_inst_id.is_empty() {
            self.mod_profiles_cache.clear();
        } else if let Ok(list) = self.db.list_mod_profiles(&self.selected_inst_id) {
            self.mod_profiles_cache = list;
        }
    }

    pub fn refresh_backup_entries(&mut self) {
        if self.selected_inst_id.is_empty() {
            self.backup_entries_cache.clear();
        } else if let Ok(list) = self
            .db
            .list_backup_entries_for_target(&self.selected_inst_id)
        {
            self.backup_entries_cache = list;
        }
    }

    pub fn refresh_perf_sessions(&mut self) {
        if let Ok(list) = self.db.list_perf_sessions(200) {
            self.perf_sessions_cache = list;
        }
    }

    pub fn refresh_selected_installation_context(&mut self) {
        self.refresh_mod_profiles();
        self.refresh_backup_entries();
        if let Some(inst) = self.selected_installation().cloned() {
            let game_dir = std::path::Path::new(&inst.game_dir);
            self.worlds = crate::minecraft::list_worlds(game_dir).unwrap_or_default();
            self.installed_mods = crate::mod_manager::list_installed_content(&inst, "mod");
            self.installed_resourcepacks =
                crate::mod_manager::list_installed_content(&inst, "resourcepack");
            self.installed_shaders = crate::mod_manager::list_installed_content(&inst, "shader");
            self.compat_report = Some(scan_compatibility_from_mods(&inst, &self.installed_mods));
            self.doctor_findings = crate::services::diagnose_game_logs(game_dir);
            self.config_files = crate::app::configuration::ConfigManager::list_configs(game_dir)
                .unwrap_or_default();
        } else {
            self.worlds.clear();
            self.installed_mods.clear();
            self.installed_resourcepacks.clear();
            self.installed_shaders.clear();
            self.compat_report = None;
            self.doctor_findings.clear();
            self.config_files.clear();
        }
    }

    pub fn refresh_selected_installation_context_async(&self) {
        let tx = self.tx.clone();
        let inst_opt = self.selected_installation().cloned();
        std::thread::spawn(move || {
            if let Some(inst) = inst_opt {
                let _ = tx.send(collect_installation_context(&inst));
            }
        });
    }

    pub fn process_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                AppEvent::Toast(msg, is_err) => self.notify(msg, is_err),
                AppEvent::DownloadProgress(p) => {
                    if p.status == "completed" || p.status == "cancelled" || p.status == "error" {
                        self.download_history.insert(
                            0,
                            DownloadHistoryItem {
                                id: Uuid::new_v4().to_string(),
                                label: p.label.clone(),
                                kind: "Installation".to_string(),
                                status: p.status.clone(),
                                size_bytes: p.total_bytes.max(p.downloaded_bytes),
                                details: p.error.clone().unwrap_or_else(|| p.stage.clone()),
                                timestamp: unix_millis_now(),
                                retry_installation_id: Some(p.task_id.clone()),
                            },
                        );
                        self.download_progress = None;
                        self.download_cancel = None;
                        self.refresh_all_db();
                    } else {
                        self.download_progress = Some(p);
                    }
                }
                AppEvent::DownloadRecorded(item) => {
                    self.download_history.insert(0, item);
                    if self.download_history.len() > 100 {
                        self.download_history.truncate(100);
                    }
                }
                AppEvent::ManifestLoaded(m) => {
                    self.manifest_loading = false;
                    self.manifest_error = None;
                    self.manifest = m;
                }
                AppEvent::ManifestError(err) => {
                    self.manifest_loading = false;
                    self.manifest_error = Some(err.clone());
                    self.notify(err, true);
                }
                AppEvent::ModrinthResults {
                    project_type,
                    hits,
                    total_hits,
                } => match project_type.as_str() {
                    "resourcepack" => {
                        self.rp_loading = false;
                        self.rp_error = None;
                        self.rp_total_hits = total_hits;
                        self.rp_hits = hits;
                    }
                    "shader" => {
                        self.sh_loading = false;
                        self.sh_error = None;
                        self.sh_total_hits = total_hits;
                        self.sh_hits = hits;
                    }
                    _ => {
                        self.mod_loading = false;
                        self.mod_error = None;
                        self.mod_total_hits = total_hits;
                        self.modrinth_hits = hits;
                    }
                },
                AppEvent::ModrinthSearchError {
                    project_type,
                    error,
                } => {
                    match project_type.as_str() {
                        "resourcepack" => {
                            self.rp_loading = false;
                            self.rp_error = Some(error.clone());
                        }
                        "shader" => {
                            self.sh_loading = false;
                            self.sh_error = Some(error.clone());
                        }
                        _ => {
                            self.mod_loading = false;
                            self.mod_error = Some(error.clone());
                        }
                    }
                    self.notify(error, true);
                }
                AppEvent::ModrinthDetailsLoaded(details) => {
                    self.selected_mod_details = Some(details);
                }
                AppEvent::ModIconLoaded(url, bytes) => {
                    if let Ok(img) = image::load_from_memory(&bytes) {
                        let rgba = img.to_rgba8();
                        let size = [rgba.width() as usize, rgba.height() as usize];
                        let color_img =
                            egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                        self.mod_icon_images.insert(url, color_img);
                    }
                }
                AppEvent::CurseForgeResults(hits) => {
                    self.mod_loading = false;
                    self.mod_error = None;
                    self.curseforge_hits = hits;
                }
                AppEvent::OnlineSkinResults(hits) => {
                    self.skins_loading = false;
                    self.skins_error = None;
                    self.online_skin_hits = hits;
                }
                AppEvent::OnlineSkinError(err) => {
                    self.skins_loading = false;
                    self.skins_error = Some(err.clone());
                    self.notify(err, true);
                }
                AppEvent::OfflineSkinInstallDone(res) => {
                    self.offline_skin_installing = false;
                    match res {
                        Ok(files) => {
                            self.offline_skin_error = None;
                            self.sync_active_skin_to_instance();
                            self.refresh_selected_installation_context();
                            self.notify(
                                if files.is_empty() {
                                    "Offline skin support already installed & configured!"
                                        .to_string()
                                } else {
                                    format!(
                                        "Installed offline skin support ({} file(s))!",
                                        files.len()
                                    )
                                },
                                false,
                            );
                        }
                        Err(e) => {
                            self.offline_skin_error = Some(e.clone());
                            self.notify(e, true);
                        }
                    }
                }
                AppEvent::ServerPinged(res) => {
                    self.server_statuses.insert(res.server_id.clone(), res);
                }
                AppEvent::MsDeviceCodePrompt(p) => {
                    self.device_code_prompt = Some(p);
                }
                AppEvent::MsLoginSuccess(acc) => {
                    self.device_code_prompt = None;
                    self.push_persistent_notif(
                        "Microsoft Account Signed In",
                        &format!("Connected as {}", acc.username),
                        "account",
                    );
                    self.notify(format!("Signed in as {}!", acc.username), false);
                    self.refresh_all_db();
                }
                AppEvent::InstallFinished {
                    inst_id,
                    ok,
                    message,
                } => {
                    self.installing_keys.remove(&format!("inst:{inst_id}"));
                    self.download_progress = None;
                    self.download_cancel = None;
                    self.push_persistent_notif(
                        if ok {
                            "Profile Installed"
                        } else {
                            "Installation Failed"
                        },
                        &message,
                        if ok { "install" } else { "error" },
                    );
                    self.notify(message, !ok);
                    self.refresh_all_db();
                }
                AppEvent::ModInstallFinished { key, ok, message } => {
                    self.installing_keys.remove(&key);
                    self.push_persistent_notif(
                        if ok {
                            "Content Installed"
                        } else {
                            "Install Failed"
                        },
                        &message,
                        if ok { "mod" } else { "error" },
                    );
                    self.notify(message, !ok);
                    self.refresh_all_db();
                }
                AppEvent::RefreshAll => {
                    self.refresh_all_db();
                }
                AppEvent::JavaRuntimesDetected(runtimes) => {
                    self.java_runtimes = runtimes;
                    self.java_scan_complete = true;
                    if self.startup_context_ready && self.dashboard_ready_ms.is_none() {
                        self.dashboard_ready_ms =
                            Some(self.process_started_at.elapsed().as_secs_f64() * 1000.0);
                    }
                }
                AppEvent::HardwareSpecsRefined(hw) => {
                    self.live_ram_total_mb = hw.total_ram_mb;
                    self.live_ram_used_mb = hw.total_ram_mb.saturating_sub(hw.available_ram_mb);
                    self.hardware = hw;
                }
                AppEvent::InstallationContextReady {
                    inst_id,
                    worlds,
                    mods,
                    resourcepacks,
                    shaders,
                    compat_report,
                    doctor_findings,
                    config_files,
                } => {
                    if inst_id.is_empty() || inst_id == self.selected_inst_id {
                        self.worlds = worlds;
                        self.installed_mods = mods;
                        self.installed_resourcepacks = resourcepacks;
                        self.installed_shaders = shaders;
                        self.compat_report = compat_report;
                        self.doctor_findings = doctor_findings;
                        self.config_files = config_files;
                    }
                    self.startup_context_ready = true;
                    if self.java_scan_complete && self.dashboard_ready_ms.is_none() {
                        self.dashboard_ready_ms =
                            Some(self.process_started_at.elapsed().as_secs_f64() * 1000.0);
                    }
                }
                AppEvent::SystemTelemetrySample {
                    cpu_percent,
                    ram_used_mb,
                    ram_total_mb,
                    available_ram_mb,
                    heavy_processes,
                } => {
                    self.live_cpu_percent = cpu_percent;
                    self.live_ram_used_mb = ram_used_mb;
                    self.live_ram_total_mb = ram_total_mb;
                    self.telemetry_history.push_at(
                        cpu_percent,
                        ram_used_mb,
                        ram_total_mb,
                        Some(unix_millis_now()),
                    );
                    self.hardware.available_ram_mb = available_ram_mb;
                    self.heavy_processes = heavy_processes;
                    self.heavy_processes_loading = false;
                    self.last_telemetry_sample = Some(Instant::now());
                }
                AppEvent::GameStarted {
                    pid,
                    prep_ms,
                    inst_name,
                    username,
                } => {
                    self.launch_in_progress = false;
                    self.game_running = true;
                    self.game_window_ready = false;
                    self.game_pid = Some(pid);
                    self.last_launch_prep_ms = Some(prep_ms);
                    self.launch_stage = format!("JVM started (PID {pid}) — booting Minecraft...");
                    self.launch_progress = self.launch_progress.max(0.25);
                    self.last_launch_status = format!("Starting (PID {pid})");
                    self.java_runtime_adapter.sync_external_status(
                        hg_runtime_java::JavaStatusSnapshot {
                            state: Some(hg_runtime_api::RuntimeState::Running),
                            pid: Some(pid),
                            message: format!("Started JVM for {inst_name} (PID {pid})"),
                            uptime_ms: None,
                        },
                    );
                    self.push_persistent_notif(
                        "Minecraft Launching",
                        &format!("Started JVM for {inst_name} as {username} (PID {pid}, {prep_ms:.0} ms prep)"),
                        "launch",
                    );
                }
                AppEvent::LaunchStage {
                    stage,
                    progress,
                    log_line,
                } => {
                    self.launch_stage = stage;
                    self.launch_progress = self.launch_progress.max(progress).clamp(0.0, 1.0);
                    if let Some(line) = log_line {
                        self.launch_last_log_line = line;
                    }
                }
                AppEvent::GameLaunchFailed(err) => {
                    self.launch_in_progress = false;
                    self.game_running = false;
                    self.game_window_ready = false;
                    self.game_pid = None;
                    self.launch_stage.clear();
                    self.launch_progress = 0.0;
                    self.launch_last_log_line.clear();
                    self.last_launch_status = "Launch Failed".to_string();
                    self.last_launch_failure = Some(err.clone());
                    self.java_runtime_adapter.sync_external_status(
                        hg_runtime_java::JavaStatusSnapshot {
                            state: Some(hg_runtime_api::RuntimeState::Failed),
                            pid: None,
                            message: format!("Launch failed: {err}"),
                            uptime_ms: None,
                        },
                    );
                    self.push_persistent_notif("Launch Failed", &err, "error");
                    self.notify(format!("Launch failed: {err}"), true);
                }
                AppEvent::GameMilestone { kind, elapsed_ms } => {
                    if kind == "first_output" && self.last_launch_first_output_ms.is_none() {
                        self.last_launch_first_output_ms = Some(elapsed_ms);
                    } else if kind == "window" && self.last_launch_to_window_ms.is_none() {
                        self.last_launch_to_window_ms = Some(elapsed_ms);
                        self.game_window_ready = true;
                        self.launch_progress = self.launch_progress.max(0.90);
                        self.launch_stage =
                            "Minecraft window open — loading resources...".to_string();
                        if let Some(pid) = self.game_pid {
                            self.last_launch_status = format!("Running (PID {pid})");
                        } else {
                            self.last_launch_status = "Running".to_string();
                        }
                    } else if kind == "menu" && self.last_launch_to_menu_ms.is_none() {
                        self.last_launch_to_menu_ms = Some(elapsed_ms);
                        self.game_window_ready = true;
                        self.launch_progress = 1.0;
                        self.launch_stage = "Running".to_string();
                        if let Some(pid) = self.game_pid {
                            self.last_launch_status = format!("Running (PID {pid})");
                        }
                    }
                }
                AppEvent::GameLogLine(line) => {
                    if self.game_recent_logs.len() >= 200 {
                        self.game_recent_logs.pop_front();
                    }
                    self.game_recent_logs.push_back(line);
                }
                AppEvent::GameExited { code, summary } => {
                    self.game_running = false;
                    self.launch_in_progress = false;
                    self.game_window_ready = false;
                    self.game_pid = None;
                    self.launch_stage.clear();
                    self.launch_progress = 0.0;
                    self.launch_last_log_line.clear();
                    self.java_runtime_adapter.sync_external_status(
                        hg_runtime_java::JavaStatusSnapshot {
                            state: Some(if code == Some(0) {
                                hg_runtime_api::RuntimeState::Stopped
                            } else {
                                hg_runtime_api::RuntimeState::Failed
                            }),
                            pid: None,
                            message: format!("Java process exited (code={code:?})"),
                            uptime_ms: None,
                        },
                    );
                    self.refresh_selected_installation_context_async();
                    match code {
                        Some(0) => {
                            self.last_launch_status = "Exited Cleanly (code 0)".to_string();
                            self.push_persistent_notif(
                                "Game Session Ended",
                                "Minecraft closed cleanly.",
                                "launch",
                            );
                            self.notify("Minecraft closed cleanly.", false);
                        }
                        Some(c) => {
                            let detail = summary.filter(|s| !s.is_empty()).unwrap_or_else(|| {
                                "Check Compatibility Manager -> Game Doctor.".to_string()
                            });
                            let msg = format!("Minecraft exited with code {c}. {detail}");
                            self.last_launch_status = format!("Crashed (code {c})");
                            self.last_launch_failure = Some(msg.clone());
                            self.push_persistent_notif("Game Exited With Error", &msg, "error");
                            self.notify(msg, true);
                        }
                        None => {
                            self.last_launch_status = "Terminated".to_string();
                            self.notify("Minecraft process terminated.", false);
                        }
                    }
                }
                AppEvent::RuntimesUpdated(snaps) => {
                    self.runtime_snapshots = snaps;
                }
                AppEvent::RuntimeLogsLoaded {
                    runtime_id,
                    entries,
                } => {
                    if self.selected_runtime_id == runtime_id {
                        self.runtime_logs = entries;
                    }
                }
                AppEvent::RuntimeActionDone { message, is_error } => {
                    self.runtime_busy = false;
                    self.notify(message, is_error);
                }
                AppEvent::NativeDiagnosticsUpdated { snapshot, error } => {
                    self.native_diagnostics_loading = false;
                    self.native_diagnostics = snapshot;
                    self.native_diagnostics_error = error;
                }
                AppEvent::GamesUpdated(list) => {
                    self.games = list;
                }
                AppEvent::GamesScanDone { added, error } => {
                    self.games_scanning = false;
                    self.games_error = error.clone();
                    if let Ok(g) = self.db.list_games() {
                        self.games = g;
                    }
                    if let Some(e) = error {
                        self.notify(format!("Game scan failed: {e}"), true);
                    } else {
                        self.notify(
                            format!("Game scan complete: {added} game(s) added/updated."),
                            false,
                        );
                    }
                }
                AppEvent::SteamScanDone { found, error } => {
                    self.steam_scanning = false;
                    self.steam_scan_error = error.clone();
                    if let Some(e) = error {
                        self.steam_discovered_games.clear();
                        self.notify(format!("Steam scan failed: {e}"), true);
                    } else {
                        let count = found.len();
                        self.steam_discovered_games = found;
                        self.notify(
                            format!("Steam scan found {count} game(s). Review below to register."),
                            false,
                        );
                    }
                }
                AppEvent::ModDepsScanDone { inst_id, result } => {
                    if inst_id == self.selected_inst_id {
                        self.mod_dep_scanning = false;
                        let clean = result.report.is_clean() && result.unsupported_jars.is_empty();
                        let summary = if clean {
                            format!(
                                "Validated {} mod(s): no dependency issues detected.",
                                result.nodes.len()
                            )
                        } else {
                            format!(
                                "Dependency scan: {} missing, {} incompatible, {} duplicate(s), {} cycle(s), {} unsupported JAR(s).",
                                result.report.missing_dependencies.len(),
                                result.report.incompatible_versions.len(),
                                result.report.duplicate_mod_ids.len(),
                                result.report.dependency_cycles.len(),
                                result.unsupported_jars.len(),
                            )
                        };
                        self.mod_dep_scan = Some(result);
                        self.notify(summary, !clean);
                    }
                }
                AppEvent::ModProfilePreviewDone {
                    inst_id,
                    profile,
                    entries,
                    preview,
                } => {
                    if inst_id == self.selected_inst_id {
                        self.mod_profile_switching = false;
                        self.mod_dep_scan = Some(preview.clone());
                        if preview.report.is_clean() {
                            if let Some(inst) = self.selected_installation().cloned() {
                                self.mod_profile_switching = true;
                                let game_dir = PathBuf::from(&inst.game_dir);
                                let mods_dir = game_dir.join("mods");
                                let bdir = self
                                    .backup_before_profile_switch
                                    .then(|| self.data_dir.join("backups").join(&inst.id));
                                let label = format!("pre-{}", profile.name);
                                let prof_name = profile.name.clone();
                                let inst_name = inst.name.clone();
                                let tx = self.tx.clone();
                                self.runtime.spawn(async move {
                                    let res = tokio::task::spawn_blocking(move || {
                                        let backup_ref =
                                            bdir.as_deref().map(|p| (p, label.as_str()));
                                        crate::mod_manager::apply_mod_profile_with_backup(
                                            &game_dir, &mods_dir, backup_ref, &entries,
                                        )
                                    })
                                    .await;
                                    match res {
                                        Ok(Ok((changed, backup_path))) => {
                                            let backup_entry = backup_path.map(|bp| {
                                                let sz = std::fs::metadata(&bp)
                                                    .map(|m| m.len())
                                                    .unwrap_or(0);
                                                crate::database::models::BackupEntry {
                                                    id: Uuid::new_v4().to_string(),
                                                    kind: "instance".to_owned(),
                                                    target_id: inst_id.clone(),
                                                    target_name: inst_name,
                                                    backup_path: bp.to_string_lossy().into_owned(),
                                                    size_bytes: sz,
                                                    created_at: unix_millis_now(),
                                                    notes: Some(format!(
                                                        "pre-switch to {prof_name}"
                                                    )),
                                                }
                                            });
                                            let _ = tx.send(AppEvent::ModProfileSwitchDone {
                                                inst_id,
                                                profile_name: prof_name,
                                                changed,
                                                backup_entry,
                                                error: None,
                                            });
                                        }
                                        Ok(Err(e)) => {
                                            let _ = tx.send(AppEvent::ModProfileSwitchDone {
                                                inst_id,
                                                profile_name: prof_name,
                                                changed: 0,
                                                backup_entry: None,
                                                error: Some(e.to_string()),
                                            });
                                        }
                                        Err(e) => {
                                            let _ = tx.send(AppEvent::ModProfileSwitchDone {
                                                inst_id,
                                                profile_name: prof_name,
                                                changed: 0,
                                                backup_entry: None,
                                                error: Some(format!(
                                                    "Profile switch panicked: {e}"
                                                )),
                                            });
                                        }
                                    }
                                });
                            }
                        } else {
                            self.notify(
                                format!(
                                    "Pre-switch check found dependency issues for '{}' — review before applying.",
                                    profile.name
                                ),
                                true,
                            );
                            self.pending_mod_profile_switch = Some((profile, entries, preview));
                        }
                    }
                }
                AppEvent::ModProfileSwitchDone {
                    inst_id,
                    profile_name,
                    changed,
                    backup_entry,
                    error,
                } => {
                    if inst_id == self.selected_inst_id {
                        self.mod_profile_switching = false;
                        self.pending_mod_profile_switch = None;
                        if let Some(entry) = backup_entry {
                            let _ = self.db.insert_backup_entry(&entry);
                            self.refresh_backup_entries();
                        }
                        if let Some(e) = error {
                            self.notify(format!("Profile switch aborted: {e}"), true);
                        } else {
                            self.refresh_selected_installation_context();
                            self.notify(
                                format!("Applied '{profile_name}' ({changed} file(s) toggled)."),
                                false,
                            );
                        }
                    }
                }
                AppEvent::ModUpdatesChecked {
                    inst_id,
                    result,
                    error,
                } => {
                    if inst_id == self.selected_inst_id {
                        self.mod_update_checking = false;
                        self.mod_update_error = error.clone();
                        if let Some(e) = error {
                            self.notify(format!("Mod update check failed: {e}"), true);
                        } else if let Some(res) = result {
                            let msg = format!(
                                "Update check complete: {} update(s) available, {} up to date, {} unmatched.",
                                res.updates.len(),
                                res.up_to_date_count,
                                res.unmatched_files.len(),
                            );
                            self.mod_update_result = Some(res);
                            self.notify(msg, false);
                        }
                    }
                }
                AppEvent::CpuFreqMeasured(freq) => {
                    self.cpu_freq_loading = false;
                    self.cpu_freq_checked = true;
                    self.cpu_freq_mhz = freq;
                }
                AppEvent::ModpackOpDone {
                    message,
                    is_error,
                    refresh,
                } => {
                    self.modpack_busy = false;
                    self.notify(message, is_error);
                    if refresh {
                        self.refresh_all_db();
                    }
                }
                AppEvent::WorldOpDone {
                    message,
                    is_error,
                    refresh,
                } => {
                    self.world_op_busy = false;
                    self.notify(message, is_error);
                    if refresh {
                        self.refresh_all_db();
                    }
                }
                AppEvent::UpdateCheckFinished {
                    checked_at_ms,
                    state,
                } => {
                    self.update_checking = false;
                    if let Some(ms) = checked_at_ms {
                        self.settings.last_update_check_at = Some(ms);
                        let _ = self.save_current_settings();
                    }
                    let is_err = matches!(state, hg_platform_core::UpdateCheckState::Error { .. });
                    let msg = match &state {
                        hg_platform_core::UpdateCheckState::UpToDate { checked_version } => {
                            format!("Up to date (v{checked_version}).")
                        }
                        hg_platform_core::UpdateCheckState::UpdateAvailable { version, .. } => {
                            format!(
                                "Verified update available: v{version} (review before installing)."
                            )
                        }
                        hg_platform_core::UpdateCheckState::Error { reason } => {
                            format!("Update check rejected (fail-closed): {reason}")
                        }
                        hg_platform_core::UpdateCheckState::Checking => "Checking...".to_owned(),
                        hg_platform_core::UpdateCheckState::Idle => "Idle.".to_owned(),
                    };
                    self.update_check_state = Some(state);
                    self.notify(msg, is_err);
                }
            }
        }
    }
}

impl Drop for AppState {
    fn drop(&mut self) {
        {
            let mut guard = self
                .telemetry_ctrl
                .signal
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            guard.1 = true;
            self.telemetry_ctrl.cv.notify_all();
        }
        if let Some(handle) = self.telemetry_thread.take() {
            let _ = handle.join();
        }
    }
}

fn collect_installation_context(inst: &Installation) -> AppEvent {
    let game_dir = std::path::Path::new(&inst.game_dir);
    let worlds = crate::minecraft::list_worlds(game_dir).unwrap_or_default();
    let mods = crate::mod_manager::list_installed_content(inst, "mod");
    let resourcepacks = crate::mod_manager::list_installed_content(inst, "resourcepack");
    let shaders = crate::mod_manager::list_installed_content(inst, "shader");
    let compat_report = Some(scan_compatibility_from_mods(inst, &mods));
    let doctor_findings = crate::services::diagnose_game_logs(game_dir);
    let config_files =
        crate::app::configuration::ConfigManager::list_configs(game_dir).unwrap_or_default();
    AppEvent::InstallationContextReady {
        inst_id: inst.id.clone(),
        worlds,
        mods,
        resourcepacks,
        shaders,
        compat_report,
        doctor_findings,
        config_files,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_event_channel_tracks_saturation_and_never_deadlocks() {
        let (tx, mut rx) = BoundedEventSender::new(16);
        for i in 0..20 {
            let _ = tx.send(AppEvent::Toast(format!("msg-{i}"), false));
        }
        assert!(tx.dropped_count() >= 4);
        assert!(tx.saturation_events() >= 4);
        let mut received = 0usize;
        while rx.try_recv().is_ok() {
            received += 1;
        }
        assert_eq!(received, 16);
    }
}

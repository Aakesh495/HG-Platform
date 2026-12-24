use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use thiserror::Error;

pub const PLATFORM_NAME: &str = "HG Platform";
pub const LAUNCHER_NAME: &str = "HG Launcher";
pub const PLATFORM_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Configuration error: {0}")]
    Config(String),
    #[error("Invalid path: {0}")]
    InvalidPath(String),
    #[error("Serialization error: {0}")]
    Serialization(#[from] serde_json::Error),
    #[error("Runtime error: {0}")]
    Runtime(String),
}

pub type PlatformResult<T> = Result<T, PlatformError>;

/// Resolves all HG Platform storage locations while preserving backward compatibility
/// with existing HG Launcher v1.1.0 user data directories.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlatformPaths {
    pub root_dir: PathBuf,
    pub platform_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub java_minecraft_dir: PathBuf,
    pub java_runtimes_dir: PathBuf,
    pub java_instances_dir: PathBuf,
    pub native_dir: PathBuf,
    pub native_runtime_dir: PathBuf,
    pub native_worlds_dir: PathBuf,
    pub native_mods_dir: PathBuf,
}

impl PlatformPaths {
    /// Builds paths rooted at `root_dir`.
    /// Existing v1.1.0 directories (`minecraft/`, `runtimes/`, `instances/`, `logs/`)
    /// are reused in place so existing user data is never moved or deleted.
    pub fn from_root(root_dir: PathBuf) -> Self {
        let platform_dir = root_dir.join("platform");
        let logs_dir = root_dir.join("logs");
        let java_minecraft_dir = root_dir.join("minecraft");
        let java_runtimes_dir = root_dir.join("runtimes");
        let java_instances_dir = root_dir.join("instances");
        let native_dir = root_dir.join("native");
        let native_runtime_dir = native_dir.join("runtime");
        let native_worlds_dir = native_dir.join("worlds");
        let native_mods_dir = native_dir.join("mods");
        Self {
            root_dir,
            platform_dir,
            logs_dir,
            java_minecraft_dir,
            java_runtimes_dir,
            java_instances_dir,
            native_dir,
            native_runtime_dir,
            native_worlds_dir,
            native_mods_dir,
        }
    }

    pub fn resolve_default() -> Self {
        let root = std::env::var("HG_PLATFORM_DATA_DIR")
            .ok()
            .or_else(|| std::env::var("HG_LAUNCHER_DATA_DIR").ok())
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::config_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("HG-Launcher")
            });
        Self::from_root(root)
    }

    pub fn ensure_platform_dirs(&self) -> PlatformResult<()> {
        fs::create_dir_all(&self.root_dir)?;
        fs::create_dir_all(&self.platform_dir)?;
        fs::create_dir_all(&self.logs_dir)?;
        Ok(())
    }

    pub fn ensure_native_dirs(&self) -> PlatformResult<()> {
        fs::create_dir_all(&self.native_dir)?;
        fs::create_dir_all(&self.native_runtime_dir)?;
        fs::create_dir_all(&self.native_worlds_dir)?;
        fs::create_dir_all(&self.native_mods_dir)?;
        Ok(())
    }

    pub fn platform_config_path(&self) -> PathBuf {
        self.platform_dir.join("platform-config.json")
    }
}

/// Platform-level configuration stored independently of game/UI state.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformConfig {
    pub schema_version: u32,
    pub preferred_runtime: String,
    pub native_runtime_exe: Option<String>,
    pub ipc_timeout_ms: u64,
    pub max_log_entries_per_runtime: usize,
    pub telemetry_interval_ms: u64,
}

impl Default for PlatformConfig {
    fn default() -> Self {
        Self {
            schema_version: 1,
            preferred_runtime: "java".to_string(),
            native_runtime_exe: None,
            ipc_timeout_ms: 5_000,
            max_log_entries_per_runtime: 1_000,
            telemetry_interval_ms: 2_500,
        }
    }
}

impl PlatformConfig {
    pub fn load_or_default(path: &Path) -> PlatformResult<Self> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        let cfg: Self = serde_json::from_str(&raw).map_err(|e| {
            PlatformError::Config(format!("Failed to parse {}: {e}", path.display()))
        })?;
        if cfg.ipc_timeout_ms < 250 || cfg.ipc_timeout_ms > 60_000 {
            return Err(PlatformError::Config(
                "ipc_timeout_ms must be between 250 and 60000".to_string(),
            ));
        }
        if cfg.max_log_entries_per_runtime == 0 || cfg.max_log_entries_per_runtime > 50_000 {
            return Err(PlatformError::Config(
                "max_log_entries_per_runtime must be between 1 and 50000".to_string(),
            ));
        }
        Ok(cfg)
    }

    pub fn save_atomic(&self, path: &Path) -> PlatformResult<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let payload = serde_json::to_string_pretty(self)?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, payload)?;
        if path.exists() {
            let bak = path.with_extension("json.bak");
            let _ = fs::copy(path, bak);
        }
        fs::rename(&tmp, path)?;
        Ok(())
    }
}

/// Origin of a metric shown in diagnostics or performance dashboards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricKind {
    /// Directly read from a verified OS, runtime, or hardware counter.
    Measured,
    /// Derived or approximated from indirect signals.
    Estimated,
    /// Sensor or counter is unavailable on this hardware/OS/configuration.
    Unsupported,
}

impl MetricKind {
    /// Uppercase badge label used in UI surfaces.
    pub fn badge_label(self) -> &'static str {
        match self {
            Self::Measured => "MEASURED",
            Self::Estimated => "ESTIMATED",
            Self::Unsupported => "UNSUPPORTED",
        }
    }
}

/// Discovery source of a game entry inside the unified Windows game library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameSource {
    /// Manually added by the user.
    Custom,
    /// Discovered via read-only Steam library manifest parsing.
    Steam,
    /// Discovered via user-selected folder scan.
    LocalFolder,
}

impl GameSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Custom => "custom",
            Self::Steam => "steam",
            Self::LocalFolder => "local_folder",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s {
            "steam" => Self::Steam,
            "local_folder" => Self::LocalFolder,
            _ => Self::Custom,
        }
    }
}

/// Availability status of a registered game entry on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameEntryStatus {
    /// Executable path exists and is readable.
    Ready,
    /// Executable or install folder was moved or removed.
    Missing,
}

impl GameEntryStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Missing => "missing",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s {
            "missing" => Self::Missing,
            _ => Self::Ready,
        }
    }
}

/// Shared metadata DTO for a non-Minecraft Windows game tracked in the unified library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameEntryDto {
    pub id: String,
    pub title: String,
    pub source: GameSource,
    pub install_dir: String,
    pub exe_path: String,
    pub launch_args: String,
    pub working_dir: Option<String>,
    pub icon_path: Option<String>,
    pub last_played_at: Option<i64>,
    pub playtime_secs: u64,
    pub status: GameEntryStatus,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Shared launch-configuration profile belonging to a game in the unified library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameProfileDto {
    pub id: String,
    pub game_id: String,
    pub name: String,
    pub launch_args: String,
    pub working_dir: Option<String>,
    pub notes: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Summary record for a completed measured performance monitoring session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PerfSessionDto {
    pub id: String,
    pub target_kind: String,
    pub target_id: String,
    pub target_name: String,
    pub started_at: i64,
    pub ended_at: i64,
    pub sample_count: usize,
    pub avg_cpu_percent: f32,
    pub peak_cpu_percent: f32,
    pub avg_ram_used_mb: u64,
    pub peak_ram_used_mb: u64,
    pub notes: Option<String>,
}

/// State of a fail-closed release manifest update check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum UpdateCheckState {
    Idle,
    Checking,
    UpToDate {
        checked_version: String,
    },
    UpdateAvailable {
        version: String,
        channel: String,
        release_notes_url: Option<String>,
    },
    Error {
        reason: String,
    },
}

/// Platform lifecycle states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlatformState {
    Initializing,
    Ready,
    ShuttingDown,
    Stopped,
}

/// Thread-safe in-memory TTL cache for reusable metadata.
#[derive(Clone)]
pub struct TtlCache<V: Clone> {
    inner: Arc<Mutex<HashMap<String, (Instant, V)>>>,
    ttl: Duration,
}

impl<V: Clone> TtlCache<V> {
    pub fn new(ttl: Duration) -> Self {
        Self {
            inner: Arc::new(Mutex::new(HashMap::new())),
            ttl,
        }
    }

    pub fn get(&self, key: &str) -> Option<V> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((inserted, val)) = guard.get(key) {
            if inserted.elapsed() < self.ttl {
                return Some(val.clone());
            }
        }
        guard.remove(key);
        None
    }

    pub fn insert(&self, key: String, val: V) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(key, (Instant::now(), val));
    }

    pub fn clear(&self) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_and_validation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("platform-config.json");
        let cfg = PlatformConfig {
            ipc_timeout_ms: 3_000,
            ..Default::default()
        };
        cfg.save_atomic(&path).expect("save");
        let loaded = PlatformConfig::load_or_default(&path).expect("load");
        assert_eq!(loaded.ipc_timeout_ms, 3_000);
        assert_eq!(loaded.preferred_runtime, "java");

        fs::write(&path, r#"{"schemaVersion":1,"preferredRuntime":"java","nativeRuntimeExe":null,"ipcTimeoutMs":10,"maxLogEntriesPerRuntime":100,"telemetryIntervalMs":2500}"#).expect("write invalid");
        assert!(PlatformConfig::load_or_default(&path).is_err());
    }

    #[test]
    fn platform_paths_preserve_legacy_layout() {
        let root = PathBuf::from("test-root");
        let paths = PlatformPaths::from_root(root.clone());
        assert_eq!(paths.java_minecraft_dir, root.join("minecraft"));
        assert_eq!(paths.java_runtimes_dir, root.join("runtimes"));
        assert_eq!(paths.java_instances_dir, root.join("instances"));
        assert_eq!(
            paths.native_runtime_dir,
            root.join("native").join("runtime")
        );
    }

    #[test]
    fn ttl_cache_expires() {
        let cache = TtlCache::new(Duration::from_millis(20));
        cache.insert("k".into(), 42u32);
        assert_eq!(cache.get("k"), Some(42));
        std::thread::sleep(Duration::from_millis(35));
        assert_eq!(cache.get("k"), None);
    }

    #[test]
    fn shared_phase4_dtos_roundtrip_json() {
        assert_eq!(MetricKind::Measured.badge_label(), "MEASURED");
        assert_eq!(MetricKind::Unsupported.badge_label(), "UNSUPPORTED");
        assert_eq!(GameSource::from_db_str("steam"), GameSource::Steam);
        assert_eq!(
            GameEntryStatus::from_db_str("missing"),
            GameEntryStatus::Missing
        );

        let entry = GameEntryDto {
            id: "g-1".to_owned(),
            title: "Example Game".to_owned(),
            source: GameSource::Custom,
            install_dir: "C:\\Games\\Example".to_owned(),
            exe_path: "C:\\Games\\Example\\game.exe".to_owned(),
            launch_args: String::new(),
            working_dir: None,
            icon_path: None,
            last_played_at: None,
            playtime_secs: 0,
            status: GameEntryStatus::Ready,
            created_at: 1,
            updated_at: 1,
        };
        let raw = serde_json::to_string(&entry).expect("serialize");
        let parsed: GameEntryDto = serde_json::from_str(&raw).expect("deserialize");
        assert_eq!(parsed, entry);
    }
}

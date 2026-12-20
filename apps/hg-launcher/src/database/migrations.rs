use crate::database::models::{LauncherSettings, ThemePreset, WindowsOptimizationState};
use anyhow::{anyhow, Result};
use chrono::Utc;
use rusqlite::Connection;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use tracing::{info, warn};

pub const CURRENT_SETTINGS_SCHEMA_VERSION: u32 = 3;
pub const CURRENT_DB_SCHEMA_VERSION: u32 = 3;

/// Creates a verified backup of `db_path` before applying schema or data migrations.
pub fn backup_existing_database(db_path: &Path) -> Result<Option<PathBuf>> {
    if !db_path.exists() {
        return Ok(None);
    }
    let ts = Utc::now().format("%Y%m%d-%H%M%S");
    let backup_name = format!(
        "{}.migration-{}.bak",
        db_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("hg-launcher.db"),
        ts
    );
    let backup_path = db_path.with_file_name(backup_name);
    fs::copy(db_path, &backup_path)?;
    info!("Created database backup at {}", backup_path.display());
    Ok(Some(backup_path))
}

/// Restores `db_path` from `backup_path` if migration fails.
pub fn rollback_database(db_path: &Path, backup_path: &Path) -> Result<()> {
    if backup_path.exists() {
        fs::copy(backup_path, db_path)?;
        warn!("Rolled back database from {}", backup_path.display());
    }
    Ok(())
}

/// Runs schema creation and idempotent column migrations matching HG-Launcher v1.1.0.
pub fn apply_schema_migrations(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        PRAGMA journal_mode = WAL;
        PRAGMA foreign_keys = ON;

        CREATE TABLE IF NOT EXISTS accounts (
          id TEXT PRIMARY KEY,
          type TEXT NOT NULL,
          username TEXT NOT NULL,
          uuid TEXT NOT NULL,
          is_active INTEGER NOT NULL DEFAULT 0,
          has_valid_token INTEGER NOT NULL DEFAULT 0,
          token_expires_at INTEGER,
          owns_minecraft INTEGER,
          skin_url TEXT,
          preferred_java_path TEXT,
          preferred_memory_mb INTEGER,
          preferred_width INTEGER,
          preferred_height INTEGER,
          encrypted_token_blob TEXT,
          created_at INTEGER NOT NULL,
          last_used_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS installations (
          id TEXT PRIMARY KEY,
          name TEXT NOT NULL,
          version_id TEXT NOT NULL,
          base_version TEXT NOT NULL,
          loader_type TEXT NOT NULL,
          loader_version TEXT,
          game_dir TEXT NOT NULL,
          java_path TEXT,
          memory_mb INTEGER NOT NULL,
          gc_type TEXT NOT NULL,
          jvm_args TEXT NOT NULL,
          resolution_width INTEGER NOT NULL,
          resolution_height INTEGER NOT NULL,
          performance_mode TEXT NOT NULL,
          icon TEXT NOT NULL,
          last_played_at INTEGER,
          created_at INTEGER NOT NULL,
          is_installed INTEGER NOT NULL DEFAULT 0,
          integrity_status TEXT DEFAULT 'unknown'
        );

        CREATE TABLE IF NOT EXISTS servers (
          id TEXT PRIMARY KEY,
          name TEXT NOT NULL,
          address TEXT NOT NULL,
          port INTEGER NOT NULL DEFAULT 25565,
          is_favorite INTEGER NOT NULL DEFAULT 0,
          offline_permitted INTEGER NOT NULL DEFAULT 0,
          notes TEXT,
          created_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS benchmarks (
          id TEXT PRIMARY KEY,
          label TEXT NOT NULL,
          installation_id TEXT NOT NULL,
          mc_version TEXT NOT NULL,
          performance_mode TEXT NOT NULL,
          world_name TEXT NOT NULL,
          render_distance INTEGER NOT NULL,
          graphics_quality TEXT NOT NULL,
          duration_sec INTEGER NOT NULL,
          avg_fps REAL NOT NULL,
          one_percent_low_fps REAL NOT NULL,
          avg_frame_time_ms REAL NOT NULL,
          peak_ram_mb REAL NOT NULL,
          notes TEXT NOT NULL,
          source TEXT NOT NULL,
          created_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS settings (
          key TEXT PRIMARY KEY,
          value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS backups (
          id TEXT PRIMARY KEY,
          kind TEXT NOT NULL,
          target_id TEXT NOT NULL,
          target_name TEXT NOT NULL,
          backup_path TEXT NOT NULL,
          size_bytes INTEGER NOT NULL,
          created_at INTEGER NOT NULL,
          notes TEXT
        );

        CREATE TABLE IF NOT EXISTS modpacks (
          id TEXT PRIMARY KEY,
          name TEXT NOT NULL,
          version TEXT NOT NULL,
          mc_version TEXT NOT NULL,
          loader_type TEXT NOT NULL,
          loader_version TEXT,
          installation_id TEXT NOT NULL,
          source_format TEXT NOT NULL,
          files_json TEXT NOT NULL,
          updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS notifications (
          id TEXT PRIMARY KEY,
          timestamp INTEGER NOT NULL,
          type TEXT NOT NULL,
          title TEXT NOT NULL,
          message TEXT NOT NULL,
          is_read INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS skins (
          id TEXT PRIMARY KEY,
          name TEXT NOT NULL,
          model TEXT NOT NULL,
          format TEXT NOT NULL,
          file_path TEXT NOT NULL,
          sha256 TEXT NOT NULL,
          source TEXT NOT NULL DEFAULT 'imported',
          category TEXT NOT NULL DEFAULT 'General',
          creator TEXT,
          remote_id TEXT,
          remote_provider TEXT,
          file_size INTEGER NOT NULL DEFAULT 0,
          is_favorite INTEGER NOT NULL DEFAULT 0,
          last_used_at INTEGER,
          deleted_at INTEGER,
          thumb_path TEXT,
          created_at INTEGER NOT NULL,
          updated_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS skin_categories (
          name TEXT PRIMARY KEY,
          created_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS skin_search_history (
          id TEXT PRIMARY KEY,
          query TEXT NOT NULL,
          category TEXT NOT NULL DEFAULT 'all',
          sort_by TEXT NOT NULL DEFAULT 'popular',
          created_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS five_stage_benchmarks (
          id TEXT PRIMARY KEY,
          stage TEXT NOT NULL,
          stage_label TEXT NOT NULL,
          installation_id TEXT NOT NULL,
          mc_version TEXT NOT NULL,
          loader_type TEXT NOT NULL,
          world_name TEXT NOT NULL,
          measurement_kind TEXT NOT NULL,
          payload_json TEXT NOT NULL,
          created_at INTEGER NOT NULL
        );
        "#,
    )?;

    let alter_statements = [
        "ALTER TABLE installations ADD COLUMN jvm_preset TEXT",
        "ALTER TABLE benchmarks ADD COLUMN simulation_distance INTEGER DEFAULT 8",
        "ALTER TABLE benchmarks ADD COLUMN mod_count INTEGER DEFAULT 0",
        "ALTER TABLE benchmarks ADD COLUMN frame_time_samples_ms TEXT",
        "ALTER TABLE skins ADD COLUMN source TEXT NOT NULL DEFAULT 'imported'",
        "ALTER TABLE skins ADD COLUMN category TEXT NOT NULL DEFAULT 'General'",
        "ALTER TABLE skins ADD COLUMN creator TEXT",
        "ALTER TABLE skins ADD COLUMN remote_id TEXT",
        "ALTER TABLE skins ADD COLUMN remote_provider TEXT",
        "ALTER TABLE skins ADD COLUMN file_size INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE skins ADD COLUMN is_favorite INTEGER NOT NULL DEFAULT 0",
        "ALTER TABLE skins ADD COLUMN last_used_at INTEGER",
        "ALTER TABLE skins ADD COLUMN deleted_at INTEGER",
        "ALTER TABLE skins ADD COLUMN thumb_path TEXT",
        "ALTER TABLE skins ADD COLUMN source_url TEXT",
        "ALTER TABLE skins ADD COLUMN legacy_converted INTEGER NOT NULL DEFAULT 0",
    ];
    for stmt in alter_statements {
        let _ = conn.execute(stmt, []);
    }

    let check: String = conn.query_row("PRAGMA integrity_check;", [], |r| r.get(0))?;
    if !check.eq_ignore_ascii_case("ok") {
        return Err(anyhow!("SQLite integrity check failed: {check}"));
    }
    conn.execute_batch(&format!(
        "PRAGMA user_version = {CURRENT_DB_SCHEMA_VERSION};"
    ))?;

    Ok(())
}

pub fn migrate_settings_json(raw: &Value, defaults: &LauncherSettings) -> (LauncherSettings, bool) {
    let Some(obj) = raw.as_object() else {
        return (defaults.clone(), true);
    };
    let raw_version = obj
        .get("schemaVersion")
        .and_then(|v| v.as_u64())
        .unwrap_or(1) as u32;

    let raw_win = obj.get("windowsOpt").and_then(|v| v.as_object());
    let windows_opt = WindowsOptimizationState {
        process_priority: raw_win
            .and_then(|w| w.get("processPriority"))
            .and_then(|v| v.as_str())
            .filter(|s| matches!(*s, "Normal" | "AboveNormal" | "High"))
            .unwrap_or(&defaults.windows_opt.process_priority)
            .to_string(),
        power_plan_switch_enabled: raw_win
            .and_then(|w| w.get("powerPlanSwitchEnabled"))
            .and_then(|v| v.as_bool())
            .unwrap_or(defaults.windows_opt.power_plan_switch_enabled),
        gpu_preference_configured: raw_win
            .and_then(|w| w.get("gpuPreferenceConfigured"))
            .and_then(|v| v.as_bool())
            .unwrap_or(defaults.windows_opt.gpu_preference_configured),
        game_mode_guidance: raw_win
            .and_then(|w| w.get("gameModeGuidance"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&defaults.windows_opt.game_mode_guidance)
            .to_string(),
    };

    let theme_preset = match obj.get("themePreset").and_then(|v| v.as_str()) {
        Some("electric_navy") => ThemePreset::ElectricNavy,
        Some("cyan_horizon") => ThemePreset::CyanHorizon,
        Some("amethyst_night") => ThemePreset::AmethystNight,
        Some("crimson_forge") => ThemePreset::CrimsonForge,
        Some("emerald_obsidian") if raw_version >= CURRENT_SETTINGS_SCHEMA_VERSION => {
            ThemePreset::EmeraldObsidian
        }
        _ => defaults.theme_preset,
    };

    let raw_accent = obj
        .get("themeAccent")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| s.starts_with('#') && (s.len() == 4 || s.len() == 7 || s.len() == 9));
    let theme_accent = if raw_version < CURRENT_SETTINGS_SCHEMA_VERSION
        && raw_accent
            .map(|s| s.eq_ignore_ascii_case("#10b981"))
            .unwrap_or(true)
    {
        defaults.theme_accent.clone()
    } else {
        raw_accent.unwrap_or(&defaults.theme_accent).to_string()
    };

    let settings = LauncherSettings {
        schema_version: CURRENT_SETTINGS_SCHEMA_VERSION,
        launcher_data_dir: obj
            .get("launcherDataDir")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&defaults.launcher_data_dir)
            .to_string(),
        default_java_path: obj
            .get("defaultJavaPath")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or(&defaults.default_java_path)
            .to_string(),
        default_memory_mb: obj
            .get("defaultMemoryMb")
            .and_then(|v| v.as_u64())
            .map(|m| m.clamp(512, 65536) as u32)
            .unwrap_or(defaults.default_memory_mb),
        minimize_on_launch: obj
            .get("minimizeOnLaunch")
            .and_then(|v| v.as_bool())
            .unwrap_or(defaults.minimize_on_launch),
        eco_mode_on_game_run: obj
            .get("ecoModeOnGameRun")
            .and_then(|v| v.as_bool())
            .unwrap_or(defaults.eco_mode_on_game_run),
        close_behavior: obj
            .get("closeBehavior")
            .and_then(|v| v.as_str())
            .filter(|s| matches!(*s, "exit" | "tray"))
            .unwrap_or(&defaults.close_behavior)
            .to_string(),
        concurrent_downloads: obj
            .get("concurrentDownloads")
            .and_then(|v| v.as_u64())
            .map(|n| n.clamp(1, 32) as u32)
            .unwrap_or(defaults.concurrent_downloads),
        ms_client_id: obj
            .get("msClientId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or(&defaults.ms_client_id)
            .to_string(),
        curse_forge_api_key: obj
            .get("curseForgeApiKey")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or(&defaults.curse_forge_api_key)
            .to_string(),
        auto_check_updates: obj
            .get("autoCheckUpdates")
            .and_then(|v| v.as_bool())
            .unwrap_or(defaults.auto_check_updates),
        last_update_check_at: obj
            .get("lastUpdateCheckAt")
            .and_then(|v| v.as_i64())
            .or(defaults.last_update_check_at),
        show_snapshots: obj
            .get("showSnapshots")
            .and_then(|v| v.as_bool())
            .unwrap_or(defaults.show_snapshots),
        theme_preset,
        custom_background_css: obj
            .get("customBackgroundCss")
            .and_then(|v| v.as_str())
            .unwrap_or(&defaults.custom_background_css)
            .to_string(),
        theme_accent,
        windows_opt,
        sidebar_collapsed: obj
            .get("sidebarCollapsed")
            .and_then(|v| v.as_bool())
            .unwrap_or(defaults.sidebar_collapsed),
        reduced_motion: obj
            .get("reducedMotion")
            .and_then(|v| v.as_bool())
            .unwrap_or(defaults.reduced_motion),
        onboarding_dismissed: obj
            .get("onboardingDismissed")
            .and_then(|v| v.as_bool())
            .unwrap_or(defaults.onboarding_dismissed),
        launch_on_startup: obj
            .get("launchOnStartup")
            .and_then(|v| v.as_bool())
            .unwrap_or(defaults.launch_on_startup),
        network_timeout_secs: obj
            .get("networkTimeoutSecs")
            .and_then(|v| v.as_u64())
            .map(|n| n.clamp(10, 300) as u32)
            .unwrap_or(defaults.network_timeout_secs),
        proxy_url: obj
            .get("proxyUrl")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .unwrap_or(&defaults.proxy_url)
            .to_string(),
    };

    (settings, raw_version < CURRENT_SETTINGS_SCHEMA_VERSION)
}

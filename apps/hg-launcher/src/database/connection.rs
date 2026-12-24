use crate::database::migrations::{
    apply_schema_migrations, backup_existing_database, migrate_settings_json, rollback_database,
    CURRENT_DB_SCHEMA_VERSION,
};
use crate::database::models::{
    AccountProfile, AccountType, BackupEntry, BenchmarkRun, FiveStageBenchmarkEntry, GcType,
    Installation, JvmPresetId, LauncherNotification, LauncherSettings, LoaderType, PerformanceMode,
    ServerEntry, SkinEntry, SkinSearchHistoryEntry,
};
use anyhow::Result;
use hg_logging::unix_millis_now;
use rusqlite::{params, Connection};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct LauncherDatabase {
    conn: Arc<Mutex<Connection>>,
    db_path: PathBuf,
}

impl LauncherDatabase {
    pub fn open(data_dir: &Path) -> Result<Self> {
        fs::create_dir_all(data_dir)?;
        let db_path = data_dir.join("hg-launcher.db");
        let existed = db_path.exists();

        let conn = Connection::open(&db_path)?;
        let user_ver: u32 = conn.query_row("PRAGMA user_version;", [], |r| r.get(0))?;

        if !existed || user_ver < CURRENT_DB_SCHEMA_VERSION {
            drop(conn);
            let backup_path = if existed {
                backup_existing_database(&db_path)?
            } else {
                None
            };
            let conn = Connection::open(&db_path)?;
            if let Err(err) = apply_schema_migrations(&conn) {
                drop(conn);
                if let Some(bak) = backup_path {
                    let _ = rollback_database(&db_path, &bak);
                }
                return Err(err);
            }
            return Ok(Self {
                conn: Arc::new(Mutex::new(conn)),
                db_path,
            });
        }

        // Fast path: schema already at CURRENT_DB_SCHEMA_VERSION
        conn.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;",
        )?;
        let check: String = conn.query_row("PRAGMA quick_check(1);", [], |r| r.get(0))?;
        if !check.eq_ignore_ascii_case("ok") {
            return Err(anyhow::anyhow!("SQLite quick_check failed: {check}"));
        }

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            db_path,
        })
    }

    fn lock_conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    // --- Settings ---
    pub fn get_settings(&self, defaults: &LauncherSettings) -> Result<LauncherSettings> {
        let conn = self.lock_conn();
        let raw_opt: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'launcher_settings'",
                [],
                |r| r.get(0),
            )
            .ok();
        let Some(raw_str) = raw_opt else {
            return Ok(defaults.clone());
        };
        let parsed: serde_json::Value =
            serde_json::from_str(&raw_str).unwrap_or(serde_json::Value::Null);
        let (migrated, changed) = migrate_settings_json(&parsed, defaults);
        if changed {
            let serialized = serde_json::to_string(&migrated)?;
            conn.execute(
                "INSERT OR REPLACE INTO settings (key, value) VALUES ('launcher_settings', ?1)",
                params![serialized],
            )?;
        }
        Ok(migrated)
    }

    pub fn save_settings(&self, settings: &LauncherSettings) -> Result<()> {
        let conn = self.lock_conn();
        let serialized = serde_json::to_string(settings)?;
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('launcher_settings', ?1)",
            params![serialized],
        )?;
        Ok(())
    }

    // --- Accounts ---
    pub fn list_accounts(&self) -> Result<Vec<AccountProfile>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, type, username, uuid, is_active, has_valid_token, token_expires_at,
                    owns_minecraft, skin_url, preferred_java_path, preferred_memory_mb,
                    preferred_width, preferred_height, encrypted_token_blob, created_at, last_used_at
             FROM accounts ORDER BY last_used_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let acc_type_str: String = r.get(1)?;
            Ok(AccountProfile {
                id: r.get(0)?,
                account_type: AccountType::from_db_str(&acc_type_str),
                username: r.get(2)?,
                uuid: r.get(3)?,
                is_active: r.get::<_, i64>(4)? != 0,
                has_valid_token: r.get::<_, i64>(5)? != 0,
                token_expires_at: r.get(6)?,
                owns_minecraft: r.get::<_, Option<i64>>(7)?.map(|v| v != 0),
                skin_url: r.get(8)?,
                preferred_java_path: r.get(9)?,
                preferred_memory_mb: r.get::<_, Option<i64>>(10)?.map(|v| v as u32),
                preferred_width: r.get::<_, Option<i64>>(11)?.map(|v| v as u32),
                preferred_height: r.get::<_, Option<i64>>(12)?.map(|v| v as u32),
                encrypted_token_blob: r.get(13)?,
                created_at: r.get(14)?,
                last_used_at: r.get(15)?,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn upsert_account(&self, acc: &AccountProfile) -> Result<()> {
        let conn = self.lock_conn();
        if acc.is_active {
            conn.execute("UPDATE accounts SET is_active = 0", [])?;
        }
        conn.execute(
            "INSERT OR REPLACE INTO accounts (
                id, type, username, uuid, is_active, has_valid_token, token_expires_at,
                owns_minecraft, skin_url, preferred_java_path, preferred_memory_mb,
                preferred_width, preferred_height, encrypted_token_blob, created_at, last_used_at
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
            params![
                acc.id,
                acc.account_type.as_str(),
                acc.username,
                acc.uuid,
                if acc.is_active { 1 } else { 0 },
                if acc.has_valid_token { 1 } else { 0 },
                acc.token_expires_at,
                acc.owns_minecraft.map(|b| if b { 1 } else { 0 }),
                acc.skin_url,
                acc.preferred_java_path,
                acc.preferred_memory_mb.map(|v| v as i64),
                acc.preferred_width.map(|v| v as i64),
                acc.preferred_height.map(|v| v as i64),
                acc.encrypted_token_blob,
                acc.created_at,
                acc.last_used_at,
            ],
        )?;
        Ok(())
    }

    pub fn switch_account(&self, account_id: &str) -> Result<()> {
        let conn = self.lock_conn();
        let now = unix_millis_now();
        conn.execute("UPDATE accounts SET is_active = 0", [])?;
        conn.execute(
            "UPDATE accounts SET is_active = 1, last_used_at = ?2 WHERE id = ?1",
            params![account_id, now],
        )?;
        Ok(())
    }

    pub fn delete_account(&self, account_id: &str) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute("DELETE FROM accounts WHERE id = ?1", params![account_id])?;
        Ok(())
    }

    // --- Installations ---
    pub fn list_installations(&self) -> Result<Vec<Installation>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, name, version_id, base_version, loader_type, loader_version, game_dir,
                    java_path, memory_mb, gc_type, jvm_preset, jvm_args, resolution_width,
                    resolution_height, performance_mode, icon, last_played_at, created_at,
                    is_installed, integrity_status
             FROM installations ORDER BY COALESCE(last_played_at, created_at) DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let loader_str: String = r.get(4)?;
            let gc_str: String = r.get(9)?;
            let jvm_preset_opt: Option<String> = r.get(10)?;
            let perf_str: String = r.get(14)?;
            Ok(Installation {
                id: r.get(0)?,
                name: r.get(1)?,
                version_id: r.get(2)?,
                base_version: r.get(3)?,
                loader_type: LoaderType::from_db_str(&loader_str),
                loader_version: r.get(5)?,
                game_dir: r.get(6)?,
                java_path: r.get(7)?,
                memory_mb: r.get::<_, i64>(8)? as u32,
                gc_type: GcType::from_db_str(&gc_str),
                jvm_preset: jvm_preset_opt.as_deref().map(JvmPresetId::from_db_str),
                jvm_args: r.get(11)?,
                resolution_width: r.get::<_, i64>(12)? as u32,
                resolution_height: r.get::<_, i64>(13)? as u32,
                performance_mode: PerformanceMode::from_db_str(&perf_str),
                icon: r.get(15)?,
                last_played_at: r.get(16)?,
                created_at: r.get(17)?,
                is_installed: r.get::<_, i64>(18)? != 0,
                integrity_status: r
                    .get::<_, Option<String>>(19)?
                    .unwrap_or_else(|| "unknown".to_string()),
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn upsert_installation(&self, inst: &Installation) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT OR REPLACE INTO installations (
                id, name, version_id, base_version, loader_type, loader_version, game_dir,
                java_path, memory_mb, gc_type, jvm_preset, jvm_args, resolution_width,
                resolution_height, performance_mode, icon, last_played_at, created_at,
                is_installed, integrity_status
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",
            params![
                inst.id,
                inst.name,
                inst.version_id,
                inst.base_version,
                inst.loader_type.as_str(),
                inst.loader_version,
                inst.game_dir,
                inst.java_path,
                inst.memory_mb as i64,
                inst.gc_type.as_str(),
                inst.jvm_preset.as_ref().map(|p| p.as_str()),
                inst.jvm_args,
                inst.resolution_width as i64,
                inst.resolution_height as i64,
                inst.performance_mode.as_str(),
                inst.icon,
                inst.last_played_at,
                inst.created_at,
                if inst.is_installed { 1 } else { 0 },
                inst.integrity_status,
            ],
        )?;
        Ok(())
    }

    pub fn delete_installation(&self, id: &str) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute("DELETE FROM installations WHERE id = ?1", params![id])?;
        Ok(())
    }

    // --- Servers ---
    pub fn list_servers(&self) -> Result<Vec<ServerEntry>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, name, address, port, is_favorite, offline_permitted, notes, created_at
             FROM servers ORDER BY is_favorite DESC, created_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ServerEntry {
                id: r.get(0)?,
                name: r.get(1)?,
                address: r.get(2)?,
                port: r.get::<_, i64>(3)? as u16,
                is_favorite: r.get::<_, i64>(4)? != 0,
                offline_permitted: r.get::<_, i64>(5)? != 0,
                notes: r.get(6)?,
                created_at: r.get(7)?,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn upsert_server(&self, server: &ServerEntry) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT OR REPLACE INTO servers (id, name, address, port, is_favorite, offline_permitted, notes, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                server.id,
                server.name,
                server.address,
                server.port as i64,
                if server.is_favorite { 1 } else { 0 },
                if server.offline_permitted { 1 } else { 0 },
                server.notes,
                server.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn delete_server(&self, id: &str) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute("DELETE FROM servers WHERE id = ?1", params![id])?;
        Ok(())
    }

    // --- Benchmarks ---
    pub fn list_benchmarks(&self) -> Result<Vec<BenchmarkRun>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, label, installation_id, mc_version, performance_mode, world_name,
                    render_distance, COALESCE(simulation_distance, 8), graphics_quality, duration_sec,
                    avg_fps, one_percent_low_fps, avg_frame_time_ms, peak_ram_mb,
                    COALESCE(mod_count, 0), frame_time_samples_ms, notes, source, created_at
             FROM benchmarks ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            let perf_str: String = r.get(4)?;
            let samples_json: Option<String> = r.get(15)?;
            let samples = samples_json
                .and_then(|s| serde_json::from_str::<Vec<f64>>(&s).ok())
                .unwrap_or_default();
            Ok(BenchmarkRun {
                id: r.get(0)?,
                label: r.get(1)?,
                installation_id: r.get(2)?,
                mc_version: r.get(3)?,
                performance_mode: PerformanceMode::from_db_str(&perf_str),
                world_name: r.get(5)?,
                render_distance: r.get::<_, i64>(6)? as u32,
                simulation_distance: r.get::<_, i64>(7)? as u32,
                graphics_quality: r.get(8)?,
                duration_sec: r.get::<_, i64>(9)? as u32,
                avg_fps: r.get(10)?,
                one_percent_low_fps: r.get(11)?,
                avg_frame_time_ms: r.get(12)?,
                peak_ram_mb: r.get(13)?,
                mod_count: r.get::<_, i64>(14)? as u32,
                frame_time_samples_ms: samples,
                notes: r.get(16)?,
                source: r.get(17)?,
                created_at: r.get(18)?,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn insert_benchmark(&self, run: &BenchmarkRun) -> Result<()> {
        let conn = self.lock_conn();
        let samples = serde_json::to_string(&run.frame_time_samples_ms)?;
        conn.execute(
            "INSERT OR REPLACE INTO benchmarks (
                id, label, installation_id, mc_version, performance_mode, world_name,
                render_distance, simulation_distance, graphics_quality, duration_sec,
                avg_fps, one_percent_low_fps, avg_frame_time_ms, peak_ram_mb,
                mod_count, frame_time_samples_ms, notes, source, created_at
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
            params![
                run.id,
                run.label,
                run.installation_id,
                run.mc_version,
                run.performance_mode.as_str(),
                run.world_name,
                run.render_distance as i64,
                run.simulation_distance as i64,
                run.graphics_quality,
                run.duration_sec as i64,
                run.avg_fps,
                run.one_percent_low_fps,
                run.avg_frame_time_ms,
                run.peak_ram_mb,
                run.mod_count as i64,
                samples,
                run.notes,
                run.source,
                run.created_at,
            ],
        )?;
        Ok(())
    }

    pub fn delete_benchmark(&self, id: &str) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute("DELETE FROM benchmarks WHERE id = ?1", params![id])?;
        Ok(())
    }

    // --- Five-Stage Benchmarks ---
    pub fn list_five_stage_benchmarks(
        &self,
        installation_id: Option<&str>,
    ) -> Result<Vec<FiveStageBenchmarkEntry>> {
        let conn = self.lock_conn();
        let mut results = Vec::new();
        if let Some(inst_id) = installation_id {
            let mut stmt = conn.prepare(
                "SELECT id, stage, stage_label, installation_id, mc_version, loader_type,
                        world_name, measurement_kind, payload_json, created_at
                 FROM five_stage_benchmarks WHERE installation_id = ?1 ORDER BY created_at DESC",
            )?;
            let rows = stmt.query_map(params![inst_id], |r| {
                let loader_str: String = r.get(5)?;
                Ok(FiveStageBenchmarkEntry {
                    id: r.get(0)?,
                    stage: r.get(1)?,
                    stage_label: r.get(2)?,
                    installation_id: r.get(3)?,
                    mc_version: r.get(4)?,
                    loader_type: LoaderType::from_db_str(&loader_str),
                    world_name: r.get(6)?,
                    measurement_kind: r.get(7)?,
                    payload_json: r.get(8)?,
                    created_at: r.get(9)?,
                })
            })?;
            results.extend(rows.filter_map(Result::ok));
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, stage, stage_label, installation_id, mc_version, loader_type,
                        world_name, measurement_kind, payload_json, created_at
                 FROM five_stage_benchmarks ORDER BY created_at DESC",
            )?;
            let rows = stmt.query_map([], |r| {
                let loader_str: String = r.get(5)?;
                Ok(FiveStageBenchmarkEntry {
                    id: r.get(0)?,
                    stage: r.get(1)?,
                    stage_label: r.get(2)?,
                    installation_id: r.get(3)?,
                    mc_version: r.get(4)?,
                    loader_type: LoaderType::from_db_str(&loader_str),
                    world_name: r.get(6)?,
                    measurement_kind: r.get(7)?,
                    payload_json: r.get(8)?,
                    created_at: r.get(9)?,
                })
            })?;
            results.extend(rows.filter_map(Result::ok));
        }
        Ok(results)
    }

    pub fn insert_five_stage_benchmark(&self, entry: &FiveStageBenchmarkEntry) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT OR REPLACE INTO five_stage_benchmarks (
                id, stage, stage_label, installation_id, mc_version, loader_type,
                world_name, measurement_kind, payload_json, created_at
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            params![
                entry.id,
                entry.stage,
                entry.stage_label,
                entry.installation_id,
                entry.mc_version,
                entry.loader_type.as_str(),
                entry.world_name,
                entry.measurement_kind,
                entry.payload_json,
                entry.created_at,
            ],
        )?;
        Ok(())
    }

    // --- Backups ---
    pub fn list_backups(&self) -> Result<Vec<BackupEntry>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, kind, target_id, target_name, backup_path, size_bytes, created_at, notes
             FROM backups ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(BackupEntry {
                id: r.get(0)?,
                kind: r.get(1)?,
                target_id: r.get(2)?,
                target_name: r.get(3)?,
                backup_path: r.get(4)?,
                size_bytes: r.get::<_, i64>(5)? as u64,
                created_at: r.get(6)?,
                notes: r.get(7)?,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn insert_backup(&self, entry: &BackupEntry) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT OR REPLACE INTO backups (id, kind, target_id, target_name, backup_path, size_bytes, created_at, notes)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                entry.id,
                entry.kind,
                entry.target_id,
                entry.target_name,
                entry.backup_path,
                entry.size_bytes as i64,
                entry.created_at,
                entry.notes,
            ],
        )?;
        Ok(())
    }

    // --- Notifications ---
    pub fn list_notifications(&self) -> Result<Vec<LauncherNotification>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, timestamp, type, title, message, is_read
             FROM notifications ORDER BY timestamp DESC LIMIT 100",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(LauncherNotification {
                id: r.get(0)?,
                timestamp: r.get(1)?,
                notif_type: r.get(2)?,
                title: r.get(3)?,
                message: r.get(4)?,
                is_read: r.get::<_, i64>(5)? != 0,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn push_notification(&self, notif: &LauncherNotification) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT OR REPLACE INTO notifications (id, timestamp, type, title, message, is_read)
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                notif.id,
                notif.timestamp,
                notif.notif_type,
                notif.title,
                notif.message,
                if notif.is_read { 1 } else { 0 },
            ],
        )?;
        Ok(())
    }

    pub fn mark_all_notifications_read(&self) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute("UPDATE notifications SET is_read = 1", [])?;
        Ok(())
    }

    // --- Skins ---
    pub fn list_skins(&self, include_deleted: bool) -> Result<Vec<SkinEntry>> {
        let conn = self.lock_conn();
        let active_id: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'active_skin_id'",
                [],
                |r| r.get(0),
            )
            .ok();
        let sql = if include_deleted {
            "SELECT id, name, model, format, file_path, sha256, source, source_url, legacy_converted,
                    category, creator, remote_id, remote_provider, file_size, is_favorite,
                    last_used_at, deleted_at, thumb_path, created_at, updated_at
             FROM skins ORDER BY updated_at DESC"
        } else {
            "SELECT id, name, model, format, file_path, sha256, source, source_url, legacy_converted,
                    category, creator, remote_id, remote_provider, file_size, is_favorite,
                    last_used_at, deleted_at, thumb_path, created_at, updated_at
             FROM skins WHERE deleted_at IS NULL ORDER BY is_favorite DESC, updated_at DESC"
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map([], |r| {
            let id: String = r.get(0)?;
            let is_active = active_id.as_deref() == Some(id.as_str());
            Ok(SkinEntry {
                id,
                name: r.get(1)?,
                model: r.get(2)?,
                format: r.get(3)?,
                file_path: r.get(4)?,
                sha256: r.get(5)?,
                source: r.get(6)?,
                source_url: r.get(7)?,
                legacy_converted: r.get::<_, Option<i64>>(8)?.unwrap_or(0) != 0,
                category: r
                    .get::<_, Option<String>>(9)?
                    .unwrap_or_else(|| "General".to_string()),
                creator: r.get(10)?,
                remote_id: r.get(11)?,
                remote_provider: r.get(12)?,
                file_size: r.get::<_, Option<i64>>(13)?.unwrap_or(0) as u64,
                is_favorite: r.get::<_, Option<i64>>(14)?.unwrap_or(0) != 0,
                last_used_at: r.get(15)?,
                deleted_at: r.get(16)?,
                thumb_path: r.get(17)?,
                is_active,
                created_at: r.get(18)?,
                updated_at: r.get(19)?,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn upsert_skin(&self, skin: &SkinEntry) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT OR REPLACE INTO skins (
                id, name, model, format, file_path, sha256, source, source_url, legacy_converted,
                category, creator, remote_id, remote_provider, file_size, is_favorite,
                last_used_at, deleted_at, thumb_path, created_at, updated_at
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",
            params![
                skin.id,
                skin.name,
                skin.model,
                skin.format,
                skin.file_path,
                skin.sha256,
                skin.source,
                skin.source_url,
                if skin.legacy_converted { 1 } else { 0 },
                skin.category,
                skin.creator,
                skin.remote_id,
                skin.remote_provider,
                skin.file_size as i64,
                if skin.is_favorite { 1 } else { 0 },
                skin.last_used_at,
                skin.deleted_at,
                skin.thumb_path,
                skin.created_at,
                skin.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn set_active_skin_id(&self, skin_id: &str) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT OR REPLACE INTO settings (key, value) VALUES ('active_skin_id', ?1)",
            params![skin_id],
        )?;
        Ok(())
    }

    pub fn get_active_skin_id(&self) -> Option<String> {
        let conn = self.lock_conn();
        conn.query_row(
            "SELECT value FROM settings WHERE key = 'active_skin_id'",
            [],
            |r| r.get(0),
        )
        .ok()
    }

    pub fn get_default_skin_id(&self) -> Option<String> {
        let conn = self.lock_conn();
        conn.query_row(
            "SELECT value FROM settings WHERE key = 'default_skin_id'",
            [],
            |r| r.get(0),
        )
        .ok()
    }

    pub fn set_default_skin_id(&self, skin_id: &str) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES ('default_skin_id', ?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![skin_id],
        )?;
        Ok(())
    }

    pub fn purge_skin(&self, skin_id: &str) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute("DELETE FROM skins WHERE id = ?1", params![skin_id])?;
        Ok(())
    }

    pub fn list_skin_categories(&self) -> Result<Vec<String>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare("SELECT name FROM skin_categories ORDER BY name ASC")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn add_skin_category(&self, name: &str) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT OR IGNORE INTO skin_categories (name, created_at) VALUES (?1, ?2)",
            params![name, unix_millis_now()],
        )?;
        Ok(())
    }

    pub fn delete_skin_category(&self, name: &str) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute("DELETE FROM skin_categories WHERE name = ?1", params![name])?;
        Ok(())
    }

    pub fn list_skin_search_history(&self) -> Result<Vec<SkinSearchHistoryEntry>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, query, category, sort_by, created_at
             FROM skin_search_history ORDER BY created_at DESC LIMIT 20",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(SkinSearchHistoryEntry {
                id: r.get(0)?,
                query: r.get(1)?,
                category: r.get(2)?,
                sort_by: r.get(3)?,
                created_at: r.get(4)?,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn add_skin_search_history(&self, entry: &SkinSearchHistoryEntry) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT OR REPLACE INTO skin_search_history (id, query, category, sort_by, created_at)
             VALUES (?1,?2,?3,?4,?5)",
            params![
                entry.id,
                entry.query,
                entry.category,
                entry.sort_by,
                entry.created_at
            ],
        )?;
        Ok(())
    }

    pub fn clear_skin_search_history(&self) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute("DELETE FROM skin_search_history", [])?;
        Ok(())
    }

    // --- Unified Windows Game Library (Phase 4.2) ---
    pub fn list_games(&self) -> Result<Vec<hg_platform_core::GameEntryDto>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, title, source, install_dir, exe_path, launch_args, working_dir,
                    icon_path, last_played_at, playtime_secs, status, created_at, updated_at
             FROM games ORDER BY title COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], |r| {
            let source_s: String = r.get(2)?;
            let status_s: String = r.get(10)?;
            Ok(hg_platform_core::GameEntryDto {
                id: r.get(0)?,
                title: r.get(1)?,
                source: hg_platform_core::GameSource::from_db_str(&source_s),
                install_dir: r.get(3)?,
                exe_path: r.get(4)?,
                launch_args: r.get(5)?,
                working_dir: r.get(6)?,
                icon_path: r.get(7)?,
                last_played_at: r.get(8)?,
                playtime_secs: r.get::<_, i64>(9)?.max(0) as u64,
                status: hg_platform_core::GameEntryStatus::from_db_str(&status_s),
                created_at: r.get(11)?,
                updated_at: r.get(12)?,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn upsert_game(&self, game: &hg_platform_core::GameEntryDto) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO games (
                id, title, source, install_dir, exe_path, launch_args, working_dir,
                icon_path, last_played_at, playtime_secs, status, created_at, updated_at
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)
             ON CONFLICT(exe_path) DO UPDATE SET
                title = excluded.title,
                install_dir = excluded.install_dir,
                launch_args = excluded.launch_args,
                working_dir = excluded.working_dir,
                icon_path = excluded.icon_path,
                status = excluded.status,
                updated_at = excluded.updated_at",
            params![
                game.id,
                game.title,
                game.source.as_str(),
                game.install_dir,
                game.exe_path,
                game.launch_args,
                game.working_dir,
                game.icon_path,
                game.last_played_at,
                game.playtime_secs as i64,
                game.status.as_str(),
                game.created_at,
                game.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn update_game_status(
        &self,
        id: &str,
        status: hg_platform_core::GameEntryStatus,
    ) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "UPDATE games SET status = ?1, updated_at = ?2 WHERE id = ?3",
            params![status.as_str(), unix_millis_now(), id],
        )?;
        Ok(())
    }

    pub fn record_game_launch(&self, id: &str) -> Result<()> {
        let now = unix_millis_now();
        let conn = self.lock_conn();
        conn.execute(
            "UPDATE games SET last_played_at = ?1, updated_at = ?1 WHERE id = ?2",
            params![now, id],
        )?;
        Ok(())
    }

    pub fn delete_game(&self, id: &str) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute("DELETE FROM games WHERE id = ?1", params![id])?;
        Ok(())
    }

    // --- Mod Profiles & Backup Index (Phase 4.3) ---
    pub fn list_mod_profiles(
        &self,
        installation_id: &str,
    ) -> Result<Vec<crate::mod_manager::ModProfile>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, installation_id, name, created_at, updated_at
             FROM mod_profiles WHERE installation_id = ?1 ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map(params![installation_id], |r| {
            Ok(crate::mod_manager::ModProfile {
                id: r.get(0)?,
                installation_id: r.get(1)?,
                name: r.get(2)?,
                created_at: r.get(3)?,
                updated_at: r.get(4)?,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn save_mod_profile_with_entries(
        &self,
        profile: &crate::mod_manager::ModProfile,
        entries: &[crate::mod_manager::ModProfileEntry],
    ) -> Result<()> {
        let mut conn = self.lock_conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO mod_profiles (id, installation_id, name, created_at, updated_at)
             VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, updated_at = excluded.updated_at",
            params![
                profile.id,
                profile.installation_id,
                profile.name,
                profile.created_at,
                profile.updated_at,
            ],
        )?;
        tx.execute(
            "DELETE FROM mod_profile_entries WHERE profile_id = ?1",
            params![profile.id],
        )?;
        for e in entries {
            tx.execute(
                "INSERT INTO mod_profile_entries (profile_id, file_name, enabled) VALUES (?1,?2,?3)",
                params![profile.id, e.file_name, if e.enabled { 1 } else { 0 }],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_mod_profile_entries(
        &self,
        profile_id: &str,
    ) -> Result<Vec<crate::mod_manager::ModProfileEntry>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT file_name, enabled FROM mod_profile_entries
             WHERE profile_id = ?1 ORDER BY file_name ASC",
        )?;
        let rows = stmt.query_map(params![profile_id], |r| {
            Ok(crate::mod_manager::ModProfileEntry {
                file_name: r.get(0)?,
                enabled: r.get::<_, i64>(1)? != 0,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn delete_mod_profile(&self, profile_id: &str) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "DELETE FROM mod_profiles WHERE id = ?1",
            params![profile_id],
        )?;
        Ok(())
    }

    pub fn rename_mod_profile(&self, profile_id: &str, new_name: &str) -> Result<()> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err(anyhow::anyhow!("Profile name cannot be empty"));
        }
        let conn = self.lock_conn();
        conn.execute(
            "UPDATE mod_profiles SET name = ?1, updated_at = ?2 WHERE id = ?3",
            params![trimmed, unix_millis_now(), profile_id],
        )?;
        Ok(())
    }

    pub fn insert_backup_entry(&self, entry: &BackupEntry) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT OR REPLACE INTO backups (
                id, kind, target_id, target_name, backup_path, size_bytes, created_at, notes
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                entry.id,
                entry.kind,
                entry.target_id,
                entry.target_name,
                entry.backup_path,
                entry.size_bytes as i64,
                entry.created_at,
                entry.notes,
            ],
        )?;
        Ok(())
    }

    pub fn list_backup_entries_for_target(&self, target_id: &str) -> Result<Vec<BackupEntry>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, kind, target_id, target_name, backup_path, size_bytes, created_at, notes
             FROM backups WHERE target_id = ?1 ORDER BY created_at DESC LIMIT 50",
        )?;
        let rows = stmt.query_map(params![target_id], |r| {
            Ok(BackupEntry {
                id: r.get(0)?,
                kind: r.get(1)?,
                target_id: r.get(2)?,
                target_name: r.get(3)?,
                backup_path: r.get(4)?,
                size_bytes: r.get::<_, i64>(5)?.max(0) as u64,
                created_at: r.get(6)?,
                notes: r.get(7)?,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn delete_backup_entry(&self, id: &str) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute("DELETE FROM backups WHERE id = ?1", params![id])?;
        Ok(())
    }

    // --- Game Profiles & Performance Sessions (Phase 5 / SQLite v6) ---
    pub fn relink_game_exe(&self, id: &str, new_exe_path: &str, install_dir: &str) -> Result<()> {
        let now = unix_millis_now();
        let conn = self.lock_conn();
        let conflict: Option<String> = conn
            .query_row(
                "SELECT title FROM games WHERE exe_path = ?1 AND id != ?2 LIMIT 1",
                params![new_exe_path, id],
                |r| r.get(0),
            )
            .ok();
        if let Some(other_title) = conflict {
            return Err(anyhow::anyhow!(
                "Another library entry ('{other_title}') is already registered for '{new_exe_path}'."
            ));
        }
        conn.execute(
            "UPDATE games SET exe_path = ?1, install_dir = ?2, status = 'ready', updated_at = ?3 WHERE id = ?4",
            params![new_exe_path, install_dir, now, id],
        )?;
        Ok(())
    }

    pub fn list_all_game_profiles(
        &self,
    ) -> Result<std::collections::HashMap<String, Vec<hg_platform_core::GameProfileDto>>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, game_id, name, launch_args, working_dir, notes, created_at, updated_at
             FROM game_profiles ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(hg_platform_core::GameProfileDto {
                id: r.get(0)?,
                game_id: r.get(1)?,
                name: r.get(2)?,
                launch_args: r.get(3)?,
                working_dir: r.get(4)?,
                notes: r.get(5)?,
                created_at: r.get(6)?,
                updated_at: r.get(7)?,
            })
        })?;
        let mut map: std::collections::HashMap<String, Vec<hg_platform_core::GameProfileDto>> =
            std::collections::HashMap::new();
        for p in rows.filter_map(Result::ok) {
            map.entry(p.game_id.clone()).or_default().push(p);
        }
        Ok(map)
    }

    pub fn list_game_profiles(
        &self,
        game_id: &str,
    ) -> Result<Vec<hg_platform_core::GameProfileDto>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, game_id, name, launch_args, working_dir, notes, created_at, updated_at
             FROM game_profiles WHERE game_id = ?1 ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map(params![game_id], |r| {
            Ok(hg_platform_core::GameProfileDto {
                id: r.get(0)?,
                game_id: r.get(1)?,
                name: r.get(2)?,
                launch_args: r.get(3)?,
                working_dir: r.get(4)?,
                notes: r.get(5)?,
                created_at: r.get(6)?,
                updated_at: r.get(7)?,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn upsert_game_profile(&self, profile: &hg_platform_core::GameProfileDto) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT INTO game_profiles (
                id, game_id, name, launch_args, working_dir, notes, created_at, updated_at
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
             ON CONFLICT(id) DO UPDATE SET
                name = excluded.name,
                launch_args = excluded.launch_args,
                working_dir = excluded.working_dir,
                notes = excluded.notes,
                updated_at = excluded.updated_at",
            params![
                profile.id,
                profile.game_id,
                profile.name,
                profile.launch_args,
                profile.working_dir,
                profile.notes,
                profile.created_at,
                profile.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn delete_game_profile(&self, profile_id: &str) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "DELETE FROM game_profiles WHERE id = ?1",
            params![profile_id],
        )?;
        Ok(())
    }

    pub fn apply_game_profile(
        &self,
        game_id: &str,
        launch_args: &str,
        working_dir: Option<&str>,
    ) -> Result<()> {
        let now = unix_millis_now();
        let conn = self.lock_conn();
        conn.execute(
            "UPDATE games SET launch_args = ?1, working_dir = ?2, updated_at = ?3 WHERE id = ?4",
            params![launch_args, working_dir, now, game_id],
        )?;
        Ok(())
    }

    pub fn insert_perf_session(&self, s: &hg_platform_core::PerfSessionDto) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "INSERT OR REPLACE INTO perf_sessions (
                id, target_kind, target_id, target_name, started_at, ended_at,
                sample_count, avg_cpu_percent, peak_cpu_percent,
                avg_ram_used_mb, peak_ram_used_mb, notes
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
            params![
                s.id,
                s.target_kind,
                s.target_id,
                s.target_name,
                s.started_at,
                s.ended_at,
                s.sample_count as i64,
                s.avg_cpu_percent,
                s.peak_cpu_percent,
                s.avg_ram_used_mb as i64,
                s.peak_ram_used_mb as i64,
                s.notes,
            ],
        )?;
        Ok(())
    }

    pub fn list_perf_sessions(
        &self,
        limit: usize,
    ) -> Result<Vec<hg_platform_core::PerfSessionDto>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            "SELECT id, target_kind, target_id, target_name, started_at, ended_at,
                    sample_count, avg_cpu_percent, peak_cpu_percent,
                    avg_ram_used_mb, peak_ram_used_mb, notes
             FROM perf_sessions ORDER BY ended_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit.clamp(1, 500) as i64], |r| {
            Ok(hg_platform_core::PerfSessionDto {
                id: r.get(0)?,
                target_kind: r.get(1)?,
                target_id: r.get(2)?,
                target_name: r.get(3)?,
                started_at: r.get(4)?,
                ended_at: r.get(5)?,
                sample_count: r.get::<_, i64>(6)?.max(0) as usize,
                avg_cpu_percent: r.get(7)?,
                peak_cpu_percent: r.get(8)?,
                avg_ram_used_mb: r.get::<_, i64>(9)?.max(0) as u64,
                peak_ram_used_mb: r.get::<_, i64>(10)?.max(0) as u64,
                notes: r.get(11)?,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn delete_perf_session(&self, id: &str) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute("DELETE FROM perf_sessions WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn update_perf_session_notes(&self, id: &str, notes: Option<&str>) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            "UPDATE perf_sessions SET notes = ?1 WHERE id = ?2",
            params![notes, id],
        )?;
        Ok(())
    }
}
